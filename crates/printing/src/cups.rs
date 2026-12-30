//!    let known = |name: String| What Doma asks the print service, and what it makes of the answers.

use crate::here::{self, Here};
use crate::ipp::{Attribute, Group, Message, clean, op, tag};
use crate::{Trouble, http, page};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where CUPS listens. systemd starts it with the first connection, and the socket is only there while printing is on.
const SOCKET: &str = "/run/cups/cups.sock";
/// On a virtual screen, `doma-fake cups` listens here, in the folder of the screen.
const ON_A_SCREEN: &str = "doma-cups.sock";
/// CUPS has to start first, and on a slow disk that takes a moment.
const PATIENCE: Duration = Duration::from_secs(15);
/// How long CUPS may take to ask a new printer what it can do. A printer that sleeps needs most of this to wake up.
const ASKING: Duration = Duration::from_secs(45);

/// Nobody has as many, and a broken service shouldn't fill the window.
const MOST_PRINTERS: usize = 500;
const MOST_DOCUMENTS: usize = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Ready,
    Printing,
    /// Somebody has paused it, or CUPS has given up on it.
    Paused,
}

/// Something that gets used up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supply {
    pub name: String,
    /// `toner`, `ink`, `opc`: a keyword of IPP.
    pub kind: String,
    pub percent: u8,
}

/// A size of paper that people know by name, in the order in which they are named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Paper {
    A3,
    A4,
    A5,
    A6,
    B5,
    Letter,
    Legal,
    Tabloid,
}

/// A printer that somebody has added, or that an app found by itself and uses right now.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Printer {
    /// How CUPS calls it. It has no spaces, and it never changes.
    pub id: String,
    /// What people call it.
    pub name: String,
    pub place: String,
    pub model: String,
    /// It prints with a driver, which has written its name behind the model.
    pub with_driver: bool,
    /// Where it is, as an address.
    pub address: String,
    pub state: State,
    /// Keywords of IPP such as `media-empty-error`. `none` isn't in here.
    pub reasons: Vec<String>,
    /// The sentence of CUPS about what it does. Not for people: [`crate::words`] has better ones.
    pub message: String,
    /// Used unless somebody chooses another.
    pub default: bool,
    /// An app has found it by itself. CUPS forgets it soon after.
    pub temporary: bool,
    pub color: Option<bool>,
    pub both_sides: Option<bool>,
    pub paper: Vec<Paper>,
    /// How the printer calls each of them.
    pub sheets: Vec<(Paper, String)>,
    /// The one that is probably in it.
    pub usual_paper: Option<Paper>,
    /// How far from each edge it can print: top, right, bottom, left, in hundredths of a millimeter.
    pub edges: Option<[u32; 4]>,
    pub supplies: Vec<Supply>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Waits,
    /// Somebody has paused it.
    Held,
    Prints,
    /// CUPS has given up on it for now.
    Stopped,
    /// It is over: printed, cancelled, or it didn't work.
    Printed,
    Cancelled,
    Failed,
}

impl Printer {
    /// It says by itself what it can do. An app that found one by itself never uses a driver either. Some older ones speak
    /// IPP in the network and need a driver all the same.
    pub fn needs_no_driver(&self) -> bool {
        self.temporary || is_driverless(&self.address) && !self.with_driver
    }
}

/// Something that waits for a printer or is being printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub number: i32,
    /// The ID of its printer.
    pub printer: String,
    pub title: String,
    pub stage: Stage,
    /// How many pages it has, if anybody has counted them.
    pub pages: Option<u32>,
    /// How many are printed.
    pub printed: u32,
    pub kilobytes: u32,
    /// When it came, in seconds since 1970.
    pub since: Option<i64>,
    /// When CUPS last began to print it.
    pub begun: Option<i64>,
}

/// Everything at one moment.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    /// The default one first, and then by name.
    pub printers: Vec<Printer>,
    /// What isn't over yet, the first one first.
    pub documents: Vec<Document>,
}

impl Look {
    pub fn printer(&self, id: &str) -> Option<&Printer> {
        self.printers.iter().find(|printer| printer.id == id)
    }

    /// What waits for this printer.
    pub fn of(&self, id: &str) -> impl Iterator<Item = &Document> {
        self.documents
            .iter()
            .filter(move |document| document.printer == id)
    }
}

/// A printer that is switched on, in the network or on USB.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub address: String,
    pub name: String,
    pub place: String,
    /// Plugged in, and not in the network.
    pub usb: bool,
    pub needs_driver: bool,
    /// Maker and model, as CUPS has understood them.
    pub model: String,
    /// What it says about itself (IEEE 1284), unchecked. [`crate::drivers::fits`] reads it.
    pub id: String,
    /// Maker and model as small letters and digits, to see that two entries are the same printer.
    same: String,
}

impl Found {
    /// Where it stands in a list: those that Doma can add come first.
    pub fn order(&self) -> (bool, String, String) {
        let name = self.name.to_lowercase();
        (self.needs_driver, name, self.address.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// A printer, by its ID.
    Pause(String),
    GoOn(String),
    CancelAll(String),
    Remove(String),
    MakeDefault(String),
    /// What people call it, and where it stands.
    Describe {
        id: String,
        name: String,
        place: String,
    },
    TestPage(String),
    /// A document, by its number.
    Hold(i32),
    Release(i32),
    /// From its first page on.
    StartAgain(i32),
    Cancel(i32),
}

/// How a sheet is turned for its other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sides {
    One,
    /// Like the pages of a book.
    LongEdge,
    /// Like a calendar. A page that lies is read like a book then.
    ShortEdge,
}

/// What is printed, and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// The ID of the printer.
    pub printer: String,
    /// What the document is called while it waits.
    pub title: String,
    pub copies: u32,
    /// `None` if the printer can only do one.
    pub sides: Option<Sides>,
    pub without_colors: bool,
    /// How the printer calls the paper, from [`Printer::sheets`].
    pub sheet: Option<String>,
}

impl Order {
    fn attributes(&self) -> Vec<Attribute> {
        let word = |name: &str, value: &str| Attribute::text(tag::KEYWORD, name, value);
        let copies = i32::try_from(self.copies.clamp(1, 999)).unwrap_or(1);
        let mut all = vec![
            Attribute::number(tag::INTEGER, "copies", copies),
            // All pages of the first copy, and then the second one.
            word(
                "multiple-document-handling",
                "separate-documents-collated-copies",
            ),
            // The pages have the size of the paper already.
            word("print-scaling", "none"),
        ];
        all.extend(self.sides.map(|sides| {
            word(
                "sides",
                match sides {
                    Sides::One => "one-sided",
                    Sides::LongEdge => "two-sided-long-edge",
                    Sides::ShortEdge => "two-sided-short-edge",
                },
            )
        }));
        if self.without_colors {
            all.push(word("print-color-mode", "monochrome"));
        }
        all.extend(self.sheet.as_deref().map(|sheet| word("media", sheet)));
        all
    }
}

/// IPP has room for 255 bytes in a name.
fn short_title(title: &str) -> String {
    let title = clean(title);
    let end = title.floor_char_boundary(200);
    match title[..end].trim() {
        "" => "Document".into(),
        title => title.to_owned(),
    }
}

/// The print service of this computer.
#[derive(Debug, Clone)]
pub struct Cups {
    socket: PathBuf,
    user: String,
    patience: Duration,
    /// Whether Avahi is asked, too.
    is_real: bool,
}

impl Cups {
    pub fn here() -> Cups {
        let on_a_screen = std::env::var_os("DOMA_SCREEN").is_some_and(|name| !name.is_empty());
        let folder = std::env::var_os("XDG_RUNTIME_DIR").filter(|_| on_a_screen);
        let is_real = folder.is_none();
        let cups = Cups::at(match folder {
            Some(folder) => PathBuf::from(folder).join(ON_A_SCREEN),
            None => SOCKET.into(),
        });
        Cups { is_real, ..cups }
    }

    pub fn at(socket: impl Into<PathBuf>) -> Cups {
        Cups {
            socket: socket.into(),
            user: me(),
            patience: PATIENCE,
            is_real: false,
        }
    }

    /// For tests that don't want to wait.
    pub fn patience(mut self, patience: Duration) -> Cups {
        self.patience = patience;
        self
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    /// Whether printing is on. Doesn't start CUPS.
    pub fn is_there(&self) -> bool {
        self.socket.exists()
    }

    async fn ask(&self, path: &str, request: Message) -> Result<Message, Trouble> {
        self.send(path, request, &[]).await
    }

    async fn send(
        &self,
        path: &str,
        request: Message,
        document: &[u8],
    ) -> Result<Message, Trouble> {
        let asked = http::ask(&self.socket, &self.user, path, &request, document, |_| {});
        let answer = tokio::time::timeout(self.patience, asked).await;
        let answer = answer.map_err(|_| Trouble::Late)??;
        went_well(&answer)?;
        Ok(answer)
    }

    /// All printers and everything that waits.
    pub async fn look(&self) -> Result<Look, Trouble> {
        let printers = Message::request(op::GET_PRINTERS).with(Attribute::texts(
            tag::KEYWORD,
            "requested-attributes",
            [
                "printer-name",
                "printer-info",
                "printer-location",
                "printer-make-and-model",
                "device-uri",
                "printer-state",
                "printer-state-reasons",
                "printer-state-message",
                "printer-type",
                "printer-is-temporary",
                "color-supported",
                "sides-supported",
                "media-supported",
                "media-default",
                "media-top-margin-supported",
                "media-right-margin-supported",
                "media-bottom-margin-supported",
                "media-left-margin-supported",
                "marker-names",
                "marker-types",
                "marker-levels",
            ],
        ));
        let documents = Message::request(op::GET_JOBS)
            .with(Attribute::text(tag::URI, "printer-uri", "ipp://localhost/"))
            .with(Attribute::text(tag::KEYWORD, "which-jobs", "not-completed"))
            .with(of_a_job());
        // One after the other: CUPS answers one at a time, and both ask the same process.
        let printers = match self.ask("/", printers).await {
            // That is how CUPS says that there is none.
            Err(Trouble::NotFound) => Vec::new(),
            answer => answer?
                .of(tag::PRINTER)
                .filter_map(printer)
                .take(MOST_PRINTERS)
                .collect(),
        };
        let documents = match self.ask("/", documents).await {
            Err(Trouble::NotFound) => Vec::new(),
            answer => answer?
                .of(tag::JOB)
                .filter_map(document)
                .take(MOST_DOCUMENTS)
                .collect(),
        };
        let mut look = Look {
            printers,
            documents,
        };
        let key = |printer: &Printer| {
            (
                !printer.default,
                printer.name.to_lowercase(),
                printer.id.clone(),
            )
        };
        let now = jiff::Timestamp::now().as_second();
        for at in 0..look.printers.len() {
            if does_not_answer(&look, &look.printers[at], now) {
                look.printers[at].reasons.push("offline".into());
            }
        }
        look.printers.sort_by_key(key);
        look.documents.sort_by_key(|document| document.number);
        Ok(look)
    }

    /// One document, also if it is over.
    pub async fn document(&self, number: i32) -> Result<Document, Trouble> {
        let request = Message::request(op::GET_JOB_ATTRIBUTES)
            .with(job_uri(number))
            .with(of_a_job());
        let answer = self.ask("/", request).await?;
        let found = answer.of(tag::JOB).find_map(document);
        found.ok_or(Trouble::NotFound)
    }

    pub async fn act(&self, act: &Act) -> Result<(), Trouble> {
        let of = |code: u16, id: &str| Message::request(code).with(printer_uri(id));
        let job = |code: u16, number: i32| Message::request(code).with(job_uri(number));
        let user = || Attribute::text(tag::NAME, "requesting-user-name", self.user.as_str());
        let request = match act {
            Act::Pause(id) => of(op::PAUSE_PRINTER, id),
            Act::GoOn(id) => of(op::RESUME_PRINTER, id),
            Act::CancelAll(id) => of(op::CANCEL_JOBS, id),
            Act::Remove(id) => of(op::DELETE_PRINTER, id),
            Act::MakeDefault(id) => of(op::SET_DEFAULT, id),
            Act::Describe { id, name, place } => of(op::ADD_PRINTER, id).group(Group::new(
                tag::PRINTER,
                [
                    Attribute::text(tag::TEXT, "printer-info", name.as_str()),
                    Attribute::text(tag::TEXT, "printer-location", place.as_str()),
                ],
            )),
            Act::TestPage(id) => {
                let look = self.look().await?;
                let printer = look.printer(id).ok_or(Trouble::NotFound)?;
                let document = page::test_page(printer);
                let request = of(op::PRINT_JOB, id)
                    .with(user())
                    .with(Attribute::text(tag::NAME, "job-name", "Test page"))
                    .with(Attribute::text(
                        tag::MIME,
                        "document-format",
                        "application/pdf",
                    ));
                let path = format!("/printers/{}", in_address(id));
                return self.send(&path, request, &document).await.map(drop);
            }
            Act::Hold(number) => job(op::HOLD_JOB, *number).with(user()),
            Act::Release(number) => job(op::RELEASE_JOB, *number).with(user()),
            Act::StartAgain(number) => {
                // Only a document that is over can be restarted. One that prints begins anew if it was held for a moment.
                let hold = job(op::HOLD_JOB, *number).with(user());
                self.ask("/jobs/", hold).await?;
                job(op::RELEASE_JOB, *number).with(user())
            }
            Act::Cancel(number) => job(op::CANCEL_JOB, *number).with(user()),
        };
        let path = match act {
            Act::Hold(_) | Act::Release(_) | Act::StartAgain(_) | Act::Cancel(_) => "/jobs/",
            _ => "/admin/",
        };
        self.ask(path, request).await.map(drop)
    }

    /// Prints a PDF, and returns the number of the document.
    pub async fn print(&self, order: &Order, document: &[u8]) -> Result<i32, Trouble> {
        let request = Message::request(op::PRINT_JOB)
            .with(printer_uri(&order.printer))
            .with(Attribute::text(
                tag::NAME,
                "requesting-user-name",
                self.user.as_str(),
            ))
            .with(Attribute::text(
                tag::NAME,
                "job-name",
                short_title(&order.title),
            ))
            .with(Attribute::text(
                tag::MIME,
                "document-format",
                "application/pdf",
            ))
            .group(Group::new(tag::JOB, order.attributes()));
        let path = format!("/printers/{}", in_address(&order.printer));
        let asked = http::ask(&self.socket, &self.user, &path, &request, document, |_| {});
        // A second for every megabyte: CUPS writes all of it to the disk before it answers.
        let long = Duration::from_secs(document.len() as u64 >> 20);
        let answer = tokio::time::timeout(self.patience + long, asked).await;
        let answer = answer.map_err(|_| Trouble::Late)??;
        went_well(&answer)?;
        let number = answer.of(tag::JOB).find_map(|job| job.number("job-id"));
        Ok(number.unwrap_or(0))
    }

    /// Looks for printers for some seconds, and tells about each as soon as it has answered.
    ///
    /// CUPS asks the network (over Avahi) and the USB ports. It doesn't call at every address of the network, and it leaves out
    /// what this computer announces, which is where a printer on USB without a driver is.
    pub async fn find(
        &self,
        seconds: u16,
        mut tell: impl FnMut(Vec<Found>) + Send,
    ) -> Result<Vec<Found>, Trouble> {
        let here = match self.is_real {
            true => here::printers().await,
            false => Vec::new(),
        };
        let here: Vec<Found> = here.iter().filter_map(announced).collect();
        if !here.is_empty() {
            tell(here.clone());
        }
        let request = Message::request(op::GET_DEVICES)
            .with(Attribute::number(tag::INTEGER, "timeout", seconds.into()))
            .with(Attribute::texts(
                tag::NAME,
                "include-schemes",
                ["dnssd", "usb"],
            ));
        let mut known = 0;
        let asked = http::ask(&self.socket, &self.user, "/", &request, &[], |message| {
            // The last one may not be whole yet.
            let whole = message.groups.len().saturating_sub(1);
            if whole > known {
                known = whole;
                tell(devices(&here, &message.groups[..whole]));
            }
        });
        let patience = self.patience + Duration::from_secs(seconds.into());
        let answer = tokio::time::timeout(patience, asked).await;
        let answer = answer.map_err(|_| Trouble::Late)??;
        match went_well(&answer) {
            Err(Trouble::NotFound) | Ok(()) => {}
            Err(trouble) => return Err(trouble),
        }
        Ok(devices(&here, &answer.groups))
    }

    /// Adds a printer that needs no driver, and returns its ID. CUPS asks the printer what it can do, and only if that works, it
    /// stays.
    pub async fn add(&self, address: &str, name: &str, place: &str) -> Result<String, Trouble> {
        if !is_driverless(address) {
            return Err(Trouble::NeedsDriver);
        }
        self.add_as(address, name, place, "everywhere").await
    }

    /// Adds a printer with a driver that is in the system. `description` is that of a [`Model`](crate::drivers::Model), and never
    /// something that a printer has said. Nobody asks the printer, so it may also be switched off.
    pub async fn add_with_driver(
        &self,
        address: &str,
        name: &str,
        place: &str,
        description: &str,
    ) -> Result<String, Trouble> {
        match self.add_as(address, name, place, description).await {
            // CUPS has no such description, or the driver isn't in the system.
            Err(Trouble::NeedsDriver) => Err(Trouble::Refused),
            added => added,
        }
    }

    async fn add_as(
        &self,
        address: &str,
        name: &str,
        place: &str,
        description: &str,
    ) -> Result<String, Trouble> {
        let look = self.look().await?;
        let id = free_id(name, &look.printers);
        self.install(&id, address, name, place, description).await?;
        Ok(id)
    }

    pub(crate) async fn install(
        &self,
        id: &str,
        address: &str,
        name: &str,
        place: &str,
        description: &str,
    ) -> Result<(), Trouble> {
        let request = Message::request(op::ADD_PRINTER)
            .with(printer_uri(id))
            .with(Attribute::text(tag::NAME, "ppd-name", description))
            .group(Group::new(
                tag::PRINTER,
                [
                    Attribute::text(tag::URI, "device-uri", address),
                    Attribute::text(tag::TEXT, "printer-info", clean(name)),
                    Attribute::text(tag::TEXT, "printer-location", clean(place)),
                    // A document waits for paper and goes on by itself, and nothing stops the whole printer.
                    Attribute::text(tag::NAME, "printer-error-policy", "retry-current-job"),
                    Attribute::flag("printer-is-shared", false),
                    Attribute::flag("printer-is-accepting-jobs", true),
                    Attribute::number(tag::ENUM, "printer-state", 3),
                ],
            ));
        // CUPS answers once it has asked the printer, and forgets it again if that went wrong.
        let asked = http::ask(&self.socket, &self.user, "/admin/", &request, &[], |_| {});
        let answer = tokio::time::timeout(self.patience.max(ASKING), asked).await;
        let answer = answer.map_err(|_| Trouble::Unreachable)??;
        match answer.code {
            // "Device error": nobody answers there.
            0x0504 => Err(Trouble::Unreachable),
            // It has answered, but not as a printer that says what it can do.
            0x0400 | 0x0404 | 0x040A | 0x040B | 0x0500 | 0x0501 => Err(Trouble::NeedsDriver),
            _ => {
                went_well(&answer)?;
                self.keep_address(id, address).await;
                Ok(())
            }
        }
    }

    /// CUPS looks up where a printer is that it knows by name, and from then on it only remembers the computer and the port. For
    /// one on USB, that is this computer, with a name that its owner can change, and a port that another printer can have next
    /// time. So it gets the name again, and looks it up whenever it prints.
    async fn keep_address(&self, id: &str, address: &str) {
        if !address.starts_with("dnssd://") {
            return;
        }
        let address = Attribute::text(tag::URI, "device-uri", address);
        let request = Message::request(op::ADD_PRINTER)
            .with(printer_uri(id))
            .group(Group::new(tag::PRINTER, [address]));
        if let Err(trouble) = self.ask("/admin/", request).await {
            tracing::warn!("a printer has the address of today: {trouble:?}");
        }
    }

    /// Asks CUPS to say on the system bus when something changes, if it doesn't do so yet. It remembers that, also after a
    /// restart.
    pub async fn subscribe(&self) -> Result<(), Trouble> {
        let of_all = || Attribute::text(tag::URI, "printer-uri", "ipp://localhost/");
        let user = || Attribute::text(tag::NAME, "requesting-user-name", self.user.as_str());
        let known = Message::request(op::GET_SUBSCRIPTIONS)
            .with(of_all())
            .with(user())
            .with(Attribute::flag("my-subscriptions", true));
        let is_ours = |group: &Group| {
            group.text("notify-recipient-uri") == Some("dbus://")
                && group.text("notify-user-data") == Some(OURS)
        };
        match self.ask("/", known).await {
            Ok(answer) if answer.of(tag::SUBSCRIPTION).any(is_ours) => return Ok(()),
            Ok(_) | Err(Trouble::NotFound) => {}
            Err(trouble) => return Err(trouble),
        }
        let request = Message::request(op::CREATE_PRINTER_SUBSCRIPTIONS)
            .with(of_all())
            .with(user())
            .group(Group::new(
                tag::SUBSCRIPTION,
                [
                    Attribute::text(tag::URI, "notify-recipient-uri", "dbus://"),
                    Attribute::texts(
                        tag::KEYWORD,
                        "notify-events",
                        [
                            "job-created",
                            "job-completed",
                            "job-state-changed",
                            "job-progress",
                            "printer-added",
                            "printer-deleted",
                            "printer-modified",
                            "printer-state-changed",
                        ],
                    ),
                    Attribute::text(tag::OCTETS, "notify-user-data", OURS),
                    // For good.
                    Attribute::number(tag::INTEGER, "notify-lease-duration", 0),
                ],
            ));
        self.ask("/", request).await.map(drop)
    }
}

/// How the subscription is known again.
const OURS: &str = "doma";

/// CUPS compares this with who the kernel says is at the other end of the socket.
fn me() -> String {
    let id = rustix::process::getuid().as_raw().to_string();
    let known = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let of = |line: &str| {
        let mut parts = line.split(':');
        let name = parts.next()?;
        (parts.nth(1)? == id).then(|| name.to_owned())
    };
    let name = known.lines().find_map(of);
    name.or_else(|| std::env::var("USER").ok())
        .filter(|name| !name.chars().any(|c| c.is_control() || c == ' '))
        .unwrap_or_else(|| "nobody".into())
}

fn went_well(answer: &Message) -> Result<(), Trouble> {
    let trouble = match answer.code {
        0..0x0100 => return Ok(()),
        0x0401..=0x0403 => Trouble::NotAllowed,
        0x0406 | 0x0407 => Trouble::NotFound,
        _ => Trouble::Refused,
    };
    if trouble != Trouble::NotFound {
        let said = clean(answer.status_message());
        tracing::warn!("the print service said {:#06x}: {said}", answer.code);
    }
    Err(trouble)
}

fn of_a_job() -> Attribute {
    Attribute::texts(
        tag::KEYWORD,
        "requested-attributes",
        [
            "job-id",
            "job-name",
            "job-state",
            "job-printer-uri",
            "job-impressions",
            "job-impressions-completed",
            "job-media-sheets-completed",
            "job-k-octets",
            "time-at-creation",
            "time-at-processing",
        ],
    )
}

fn printer_uri(id: &str) -> Attribute {
    let uri = format!("ipp://localhost/printers/{}", in_address(id));
    Attribute::text(tag::URI, "printer-uri", uri)
}

fn job_uri(number: i32) -> Attribute {
    let uri = format!("ipp://localhost/jobs/{number}");
    Attribute::text(tag::URI, "job-uri", uri)
}

/// A name as a part of an address.
fn in_address(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte.into());
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// The other way round.
pub(crate) fn from_address(name: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = name.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| byte == b'%');
        let code =
            code.and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(byte));
        rest = &after[if code.is_some() { 2 } else { 0 }..];
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// An ID for a printer with this name that no other has. CUPS takes no spaces, no `/` and no `#`, and other programs show it.
fn free_id(name: &str, printers: &[Printer]) -> String {
    let mut id = String::new();
    for c in name.chars() {
        match c {
            c if c.is_ascii_alphanumeric() || c == '-' || c == '.' => id.push(c),
            _ if id.ends_with('_') || id.is_empty() => {}
            _ => id.push('_'),
        }
        if id.len() == 60 {
            break;
        }
    }
    let id = id.trim_end_matches('_');
    let id = if id.is_empty() { "Printer" } else { id };
    let is_free = |id: &String| {
        !printers
            .iter()
            .any(|printer| printer.id.eq_ignore_ascii_case(id))
    };
    let more = (2..).map(|at| format!("{id}_{at}"));
    let mut names = std::iter::once(id.to_owned()).chain(more);
    names.find(is_free).unwrap_or_default()
}

/// Whether CUPS tries in vain to reach a printer. There is no keyword for that, only a sentence, and in between the one that it
/// tries again.
fn does_not_answer(look: &Look, printer: &Printer, now: i64) -> bool {
    const LONG: i64 = 60;
    let says = |words: &str| printer.message.contains(words);
    let mut prints = look
        .of(&printer.id)
        .filter(|document| document.stage == Stage::Prints);
    let Some(document) = prints.next() else {
        return false;
    };
    says("may not exist or is unavailable")
        || says("is not responding")
        || says("is unreachable")
        || says("Unable to locate printer")
        // This one is for every document, for a moment. CUPS has a keyword for it, and the sentence can be in another language.
        || (printer.reasons.iter().any(|reason| reason == "connecting-to-device")
            || says("Connecting to printer"))
            && document.begun.is_some_and(|begun| now - begun > LONG)
}

fn state_of(number: Option<i32>) -> State {
    match number {
        Some(4) => State::Printing,
        Some(5) => State::Paused,
        _ => State::Ready,
    }
}

fn printer(group: &Group) -> Option<Printer> {
    /// Bits of `printer-type`, a number that only CUPS has.
    const IS_CLASS: i32 = 0x0001;
    const IS_DEFAULT: i32 = 0x0002_0000;
    let id = group.text("printer-name")?;
    let kind = group.number("printer-type").unwrap_or(0);
    // It is a part of addresses and of IDs on screen.
    if id.is_empty() || id.len() > 127 || clean(id) != id || kind & IS_CLASS != 0 {
        return None;
    }
    let line = |name: &str| clean(group.text(name).unwrap_or_default());
    let name = Some(line("printer-info")).filter(|name| !name.is_empty());
    let reasons = group.texts("printer-state-reasons").map(clean);
    let sides = group.get("sides-supported").is_some();
    let mut paper: Vec<Paper> = group
        .texts("media-supported")
        .filter_map(paper_of)
        .collect();
    paper.sort();
    paper.dedup();
    let edge =
        |side: &str| smallest_edge(&group.numbers(&format!("media-{side}-margin-supported")));
    let edges = [edge("top"), edge("right"), edge("bottom"), edge("left")];
    let sheets = paper
        .iter()
        .filter_map(|paper| Some((*paper, sheet_of(group, *paper)?)));
    let kinds: Vec<&str> = group.texts("marker-types").collect();
    let levels = group.numbers("marker-levels");
    let supplies = group.texts("marker-names").enumerate();
    let supplies = supplies.filter_map(|(at, name)| {
        // Below 0, the printer doesn't know.
        let percent = u8::try_from(*levels.get(at)?).ok()?.min(100);
        Some(Supply {
            name: clean(name),
            kind: clean(kinds.get(at).copied().unwrap_or_default()),
            percent,
        })
    });
    Some(Printer {
        id: id.into(),
        name: name.unwrap_or_else(|| id.replace('_', " ")),
        place: line("printer-location"),
        model: model_of(&line("printer-make-and-model")),
        with_driver: crate::drivers::has_driver(&line("printer-make-and-model")),
        address: group.text("device-uri").unwrap_or_default().into(),
        state: state_of(group.number("printer-state")),
        reasons: reasons.filter(|reason| reason != "none").take(20).collect(),
        message: line("printer-state-message"),
        default: kind & IS_DEFAULT != 0,
        temporary: group.flag("printer-is-temporary").unwrap_or(false),
        color: group.flag("color-supported"),
        both_sides: sides.then(|| {
            let mut sides = group.texts("sides-supported");
            sides.any(|side| side.starts_with("two-sided"))
        }),
        sheets: sheets.collect(),
        usual_paper: group.text("media-default").and_then(paper_of),
        edges: match edges {
            [Some(top), Some(right), Some(bottom), Some(left)] => Some([top, right, bottom, left]),
            _ => None,
        },
        paper,
        supplies: supplies.take(20).collect(),
    })
}

/// The smallest edge that stays white. Some printers also name 0, but they print to the edge only if they are asked for that
/// with every sheet.
fn smallest_edge(all: &[i32]) -> Option<u32> {
    let known = all.iter().filter_map(|edge| u32::try_from(*edge).ok());
    let known = known.filter(|edge| *edge <= 5000);
    known.clone().filter(|edge| *edge > 0).min().or(known.min())
}

/// How a printer calls this paper. It can have several names for it, and the usual one is the shortest.
fn sheet_of(group: &Group, paper: Paper) -> Option<String> {
    let names = group
        .texts("media-supported")
        .filter(|name| paper_of(name) == Some(paper));
    let fits = |name: &&str| name.len() < 100 && clean(name) == **name;
    names
        .filter(fits)
        .min_by_key(|name| name.len())
        .map(str::to_owned)
}

/// CUPS adds what it has made of a printer without a driver, such as "- IPP Everywhere".
fn model_of(model: &str) -> String {
    let end = model.find(" - IPP Everywhere");
    let model = model[..end.unwrap_or(model.len())].trim();
    crate::drivers::without_driver(model).to_owned()
}

fn paper_of(name: &str) -> Option<Paper> {
    let known = [
        ("iso_a3_", Paper::A3),
        ("iso_a4_", Paper::A4),
        ("iso_a5_", Paper::A5),
        ("iso_a6_", Paper::A6),
        ("jis_b5_", Paper::B5),
        ("iso_b5_", Paper::B5),
        ("na_letter_", Paper::Letter),
        ("na_legal_", Paper::Legal),
        ("na_ledger_", Paper::Tabloid),
    ];
    let of = |(start, paper): &(&str, Paper)| name.starts_with(start).then_some(*paper);
    known.iter().find_map(of)
}

fn document(group: &Group) -> Option<Document> {
    let count = |name: &str| {
        group
            .number(name)
            .and_then(|count| u32::try_from(count).ok())
    };
    let time = |name: &str| group.number(name).filter(|time| *time > 0).map(i64::from);
    let printer = group.text("job-printer-uri").unwrap_or_default();
    let title = clean(group.text("job-name").unwrap_or_default());
    let printed = count("job-impressions-completed").max(count("job-media-sheets-completed"));
    Some(Document {
        number: group.number("job-id")?,
        printer: from_address(printer.rsplit('/').next().unwrap_or_default()),
        title: match title.is_empty() {
            true => "Document without a name".into(),
            false => title,
        },
        stage: match group.number("job-state")? {
            4 => Stage::Held,
            5 => Stage::Prints,
            6 => Stage::Stopped,
            7 => Stage::Cancelled,
            8 => Stage::Failed,
            9 => Stage::Printed,
            _ => Stage::Waits,
        },
        pages: count("job-impressions").filter(|pages| *pages > 0),
        printed: printed.unwrap_or(0),
        kilobytes: count("job-k-octets").unwrap_or(0),
        since: time("time-at-creation"),
        begun: time("time-at-processing"),
    })
}

/// Whether a printer at this address says by itself what it can do.
pub(crate) fn is_driverless(address: &str) -> bool {
    let address = address.to_ascii_lowercase();
    let is_ipp = address.starts_with("ipp://") || address.starts_with("ipps://");
    let is_named = address.starts_with("dnssd://")
        && (address.contains("._ipp._tcp") || address.contains("._ipps._tcp"));
    is_ipp || is_named
}

/// What the groups of an answer about devices are. A printer on USB can be in there twice, with a driver and without one, and
/// so can one in the network. The one without a driver counts.
fn devices(here: &[Found], groups: &[Group]) -> Vec<Found> {
    let groups = groups.iter().filter(|group| group.tag == tag::PRINTER);
    let mut all = here.to_vec();
    for found in groups.filter_map(device).take(MOST_PRINTERS) {
        let same = all.iter_mut().find(|known| {
            known.address == found.address
                || (known.same == found.same && (known.usb || known.usb == found.usb))
                || (known.same == found.same && found.usb)
        });
        match same {
            Some(known) => {
                let usb = known.usb || found.usb;
                if known.needs_driver && !found.needs_driver {
                    *known = found;
                }
                known.usb = usb;
            }
            None => all.push(found),
        }
    }
    all.sort_by_key(Found::order);
    all
}

pub(crate) fn device(group: &Group) -> Option<Found> {
    let line = |name: &str| clean(group.text(name).unwrap_or_default());
    let mut found = found(
        group.text("device-uri")?,
        line("device-make-and-model"),
        line("device-info"),
        line("device-location"),
    )?;
    found.id = group.text("device-id").unwrap_or_default().into();
    Some(found)
}

/// One that this computer announces. CUPS finds it by this address, although it doesn't list it.
fn announced(here: &Here) -> Option<Found> {
    let (name, domain) = (in_address(&here.name), in_address(&here.domain));
    let address = format!("dnssd://{name}._ipp._tcp.{domain}/");
    let (model, place) = (here.model.clone(), here.place.clone());
    found(&address, model, clean(&here.name), place)
}

fn found(address: &str, model: String, info: String, place: String) -> Option<Found> {
    let (scheme, _) = address.split_once(':')?;
    // CUPS also names ways to print that no printer has answered on.
    if !address.contains("://") || clean(address) != address {
        return None;
    }
    let known = |name: String| Some(name).filter(|name| !name.is_empty() && name != "Unknown");
    let (model, info) = (known(model), known(info));
    let on_usb = |name: &str| name.ends_with("(USB)") || name.ends_with("[USB]");
    let usb = scheme == "usb" || info.as_deref().is_some_and(on_usb);
    // What it calls itself is what its owner may have changed. On USB there is only the model.
    let name = info.clone().or_else(|| model.clone())?;
    let name = name.trim_end_matches("(USB)").trim_end_matches("[USB]");
    let same = model.clone().or(info).unwrap_or_default().to_lowercase();
    let same = same.trim_end_matches("(usb)").replace("series", "");
    Some(Found {
        address: address.into(),
        name: name.trim_end().trim_end_matches(" Series").to_owned(),
        place,
        usb,
        needs_driver: !is_driverless(address),
        model: model.unwrap_or_default(),
        id: String::new(),
        same: same.chars().filter(|c| c.is_alphanumeric()).collect(),
    })
}

/// What somebody has typed as the address of a printer, as one that CUPS takes: `192.168.1.20`, `printer.local` or a whole one.
/// `None` if it can't be one.
pub fn address_of(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let fits = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '<' | '>' | '\\' | '@');
    if typed.is_empty() || typed.len() > 200 || !typed.chars().all(fits) {
        return None;
    }
    let (scheme, rest) = match typed.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("ipp".into(), typed),
    };
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let fits = |c: char| c.is_ascii_alphanumeric() || "-._:[]%".contains(c);
    if host.is_empty() || !host.chars().all(fits) {
        return None;
    }
    // Where every printer without a driver answers.
    Some(match (path, scheme.as_str()) {
        ("", "ipp" | "ipps") => format!("{scheme}://{host}/ipp/print"),
        ("", _) => format!("{scheme}://{host}"),
        _ => format!("{scheme}://{host}/{path}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_printer_that_ipp_usb_announces_is_the_one_on_the_usb_port() {
        let here = Here {
            name: "Xerox B230 (USB)".into(),
            domain: "local".into(),
            model: "Xerox B230".into(),
            place: String::new(),
        };
        let here = announced(&here).unwrap();
        let port = Group::new(
            tag::PRINTER,
            [
                Attribute::text(tag::URI, "device-uri", "usb://Xerox/B230?serial=2"),
                Attribute::text(tag::TEXT, "device-make-and-model", "Xerox B230"),
                Attribute::text(tag::TEXT, "device-info", "Xerox B230"),
            ],
        );
        let all = devices(&[here], &[port]);
        let [found] = all.as_slice() else {
            panic!("{all:?}");
        };
        assert_eq!(found.name, "Xerox B230");
        assert!(found.usb && !found.needs_driver);
        let added = Printer {
            address: found.address.clone(),
            ..Printer::default()
        };
        assert!(crate::words::is_on_usb(&added), "{}", found.address);
    }
}
