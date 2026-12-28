//! A made-up print service that answers IPP over a socket, for tests and for virtual screens.
//!
//! Nothing in it happens by itself. [`World::wish`] says what does, in a few words such as `empty canon`, and [`wish`] sends
//! them to one that runs in another program.

use crate::cups::{Cups, Paper};
use crate::ipp::{Attribute, Group, Message, Reader, op, tag};
use crate::{Trouble, drivers, http};
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;

/// Only this service knows it: the words are in `doma-wish`.
const WISH: u16 = 0x7F00;

#[derive(Debug, Clone, Default)]
pub struct Printer {
    pub id: String,
    pub name: String,
    pub place: String,
    pub model: String,
    pub address: String,
    pub paused: bool,
    /// What it does, as a sentence of CUPS.
    pub message: &'static str,
    pub reasons: Vec<String>,
    pub color: bool,
    pub both_sides: bool,
    pub paper: Vec<&'static str>,
    /// The smallest edge at the bottom, in hundredths of a millimeter. The others are smaller.
    pub edge: i32,
    pub toner: Option<i32>,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub number: i32,
    pub printer: String,
    pub title: String,
    /// As in IPP: 3 waits, 4 is held, 5 prints, 7 is cancelled, 8 has failed, and 9 is printed.
    pub state: i32,
    pub pages: Option<i32>,
    pub printed: i32,
    pub kilobytes: i32,
    pub since: i32,
    /// Since when it prints, and 0 before that.
    pub begun: i32,
}

/// What `CUPS-Get-Devices` finds.
#[derive(Debug, Clone)]
pub struct Device {
    pub address: &'static str,
    /// What it says about itself (IEEE 1284).
    pub id: &'static str,
    pub name: &'static str,
    pub model: &'static str,
    pub place: &'static str,
}

/// How it answers, for tests of what happens then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Manners {
    #[default]
    Good,
    /// Takes the question and never says anything.
    Silent,
    /// Says something that isn't IPP.
    Babbles,
    /// Breaks off in the middle of the answer.
    BreaksOff,
    /// Says that it doesn't want to, with this status.
    Refuses(u16),
}

#[derive(Debug, Clone, Default)]
pub struct World {
    pub printers: Vec<Printer>,
    pub jobs: Vec<Job>,
    pub devices: Vec<Device>,
    pub default: String,
    pub manners: Manners,
    /// How long it thinks before each answer.
    pub thinks: Duration,
    /// The drivers that are in the system, by their names in the profile.
    pub drivers: Vec<String>,
    /// Addresses at which nobody answers.
    pub away: Vec<String>,
    pub subscribed: usize,
    /// The numbers of everything that it was asked for.
    pub asked: Vec<u16>,
    /// What the files looked like that were printed.
    pub files: Vec<Vec<u8>>,
    /// How each of them was wanted, in the words of IPP.
    pub orders: Vec<Group>,
}

const HP: &str = "HP_LaserJet_Pro_M404";

impl World {
    /// The three printers of the pictures. One prints, and one has no paper.
    pub fn studio() -> World {
        let paper = |names: &[&'static str]| names.to_vec();
        let printer = |id: &str, name: &str, place: &str| Printer {
            id: id.into(),
            name: name.into(),
            place: place.into(),
            model: name.into(),
            address: format!("ipps://{id}.local/ipp/print"),
            paper: paper(&["iso_a4_210x297mm", "na_letter_8.5x11in"]),
            ..Printer::default()
        };
        let job = |number, printer: &str, title: &str, state, pages, kilobytes, since| Job {
            number,
            printer: printer.into(),
            title: title.into(),
            state,
            pages: Some(pages),
            printed: i32::from(state == 5 && printer == HP),
            kilobytes,
            since,
            begun: if state == 5 { since } else { 0 },
        };
        World {
            printers: vec![
                Printer {
                    model: "HP LaserJet Pro M404dn".into(),
                    both_sides: true,
                    toner: Some(58),
                    edge: 420,
                    paper: paper(&["na_letter_8.5x11in", "iso_a5_148x210mm", "iso_a4_210x297mm"]),
                    ..printer(HP, "HP LaserJet Pro M404", "Study")
                },
                Printer {
                    address: "usb://Brother/HL-2030?serial=1".into(),
                    ..printer("Brother_HL-2030", "Brother HL-2030", "")
                },
                Printer {
                    color: true,
                    reasons: vec!["media-empty-error".into()],
                    ..printer("Canon_TS5300", "Canon TS5300", "Kitchen")
                },
            ],
            jobs: vec![
                job(1, HP, "Shot list.pdf", 5, 5, 212, 1_798_117_440),
                job(2, HP, "Ferry times - Firefox", 3, 1, 88, 1_798_117_500),
                job(3, "Canon_TS5300", "Boarding pass", 5, 1, 41, 1_798_117_500),
            ],
            devices: vec![
                Device {
                    address: "dnssd://Epson%20ET-2850._ipps._tcp.local/?uuid=1",
                    id: "",
                    name: "Epson ET-2850",
                    model: "EPSON ET-2850 Series",
                    place: "Kitchen",
                },
                Device {
                    address: "usb://Xerox/B230?serial=2",
                    id: "",
                    name: "Xerox B230",
                    model: "Xerox B230",
                    place: "",
                },
                Device {
                    address: "dnssd://Xerox%20B230%20(USB)._ipp._tcp.local/?uuid=2",
                    id: "",
                    name: "Xerox B230 (USB)",
                    model: "Xerox B230",
                    place: "",
                },
                Device {
                    address: "usb://Samsung/ML-1640%20Series?serial=3",
                    id: "MFG:Samsung;MDL:ML-1640 Series;CMD:SPL,FWV,PIC,EXT;CLS:PRINTER;",
                    name: "Samsung ML-1640 Series",
                    model: "Samsung ML-1640 Series",
                    place: "",
                },
            ],
            default: HP.into(),
            ..World::default()
        }
    }

    /// The same without anything that waits.
    pub fn quiet() -> World {
        let mut world = World::studio();
        world.jobs.clear();
        for printer in &mut world.printers {
            printer.reasons.clear();
        }
        world
    }

    /// Lets something happen. The printer is the one whose ID begins with the word, in small or large letters.
    ///
    /// `print hp 5 Shot list.pdf`, `page hp`, `done hp`, `fail hp`, `empty hp`, `jam hp`, `well hp`, and `away hp` for one
    /// that is switched off. `drivers splix,brlaser` are in the system from now on.
    pub fn wish(&mut self, words: &str) -> bool {
        let (what, rest) = words.split_once(' ').unwrap_or((words, ""));
        if what == "drivers" {
            self.drivers = rest.split(',').map(str::to_owned).collect();
            return true;
        }
        let (id, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        let id = id.to_lowercase();
        let of = |printer: &&mut Printer| printer.id.to_lowercase().starts_with(&id);
        let Some(printer) = self.printers.iter_mut().find(of) else {
            return false;
        };
        let id = printer.id.clone();
        let prints = |job: &&mut Job| job.printer == id && matches!(job.state, 3 | 5);
        match what {
            "print" => {
                let (pages, title) = rest.split_once(' ').unwrap_or(("1", rest));
                self.print(&id, title, pages.parse().ok());
            }
            "page" => {
                if let Some(job) = self.jobs.iter_mut().find(prints) {
                    job.printed += 1;
                }
            }
            "done" | "fail" => {
                if let Some(job) = self.jobs.iter_mut().find(prints) {
                    job.state = if what == "done" { 9 } else { 8 };
                }
            }
            "empty" => printer.reasons = vec!["media-empty-error".into()],
            "jam" => printer.reasons = vec!["media-jam-error".into()],
            "away" => {
                printer.message = "The printer may not exist or is unavailable at this time.";
            }
            "well" => {
                printer.reasons.clear();
                printer.message = "";
            }
            _ => return false,
        }
        self.go_on();
        true
    }

    fn print(&mut self, printer: &str, title: &str, pages: Option<i32>) -> i32 {
        let number = self.jobs.iter().map(|job| job.number).max().unwrap_or(0) + 1;
        self.jobs.push(Job {
            number,
            printer: printer.into(),
            title: title.into(),
            state: 3,
            pages,
            printed: 0,
            kilobytes: 2,
            since: 1_798_117_560,
            begun: 0,
        });
        number
    }

    /// Each printer that isn't paused takes the first document that waits for it.
    fn go_on(&mut self) {
        for printer in &self.printers {
            let of = |job: &&mut Job| job.printer == printer.id;
            let busy = self.jobs.iter_mut().filter(of).any(|job| job.state == 5);
            if busy || printer.paused {
                continue;
            }
            let mut waits = self.jobs.iter_mut().filter(of).filter(|job| job.state == 3);
            if let Some(job) = waits.next() {
                (job.state, job.printed) = (5, 0);
                let now = jiff::Timestamp::now().as_second();
                job.begun = i32::try_from(now).unwrap_or(0);
            }
        }
    }

    fn answer(&mut self, request: &Message, document: &[u8]) -> Result<Vec<Group>, u16> {
        const NOT_FOUND: u16 = 0x0406;
        const NOT_POSSIBLE: u16 = 0x0404;
        let begin = request.groups.first().ok_or(0x0400_u16)?;
        let last = |name: &str| {
            let uri = begin.text(name).unwrap_or_default();
            uri.rsplit('/').next().unwrap_or_default().to_owned()
        };
        let (id, number) = (last("printer-uri"), last("job-uri").parse().unwrap_or(0));
        let at = self.printers.iter().position(|printer| printer.id == id);
        match request.code {
            op::GET_PRINTERS if self.printers.is_empty() => return Err(NOT_FOUND),
            op::GET_PRINTERS => return Ok(self.printers.iter().map(|p| self.about(p)).collect()),
            op::GET_JOBS => {
                let open = self.jobs.iter().filter(|job| job.state < 7);
                return Ok(open.map(about_job).collect());
            }
            op::GET_JOB_ATTRIBUTES => {
                let job = self.jobs.iter().find(|job| job.number == number);
                return Ok(vec![about_job(job.ok_or(NOT_FOUND)?)]);
            }
            op::GET_SUBSCRIPTIONS if self.subscribed == 0 => return Err(NOT_FOUND),
            op::GET_SUBSCRIPTIONS => {
                let ours = [
                    Attribute::text(tag::URI, "notify-recipient-uri", "dbus://"),
                    Attribute::text(tag::OCTETS, "notify-user-data", "doma"),
                ];
                return Ok(vec![Group::new(tag::SUBSCRIPTION, ours)]);
            }
            op::CREATE_PRINTER_SUBSCRIPTIONS => self.subscribed += 1,
            op::HOLD_JOB | op::RELEASE_JOB | op::CANCEL_JOB => {
                let job = self.jobs.iter_mut().find(|job| job.number == number);
                let job = job.ok_or(NOT_FOUND)?;
                job.state = match (request.code, job.state) {
                    (_, 7..) => return Err(NOT_POSSIBLE),
                    (op::HOLD_JOB, _) => 4,
                    (op::RELEASE_JOB, 4) => 3,
                    (op::CANCEL_JOB, _) => 7,
                    (_, state) => state,
                };
            }
            op::ADD_PRINTER => {
                let new = request.of(tag::PRINTER).next().ok_or(0x0400_u16)?;
                let text = |name: &str| new.text(name).map(str::to_owned);
                let is_new = begin.text("ppd-name").is_some();
                if let Some(address) = text("device-uri").filter(|_| is_new) {
                    if self.away.contains(&address) {
                        return Err(0x0504);
                    }
                    // As CUPS does: it looks up the name, and remembers what it has found.
                    let address = match address.starts_with("dnssd://") {
                        true => "ipp://harbor.local:60000/ipp/print".into(),
                        false => address,
                    };
                    let model = match begin.text("ppd-name") {
                        Some("everywhere") | None => text("printer-info").unwrap_or_default(),
                        Some(name) => self.described(name).ok_or(0x0500_u16)?,
                    };
                    self.printers.push(Printer {
                        id: id.clone(),
                        model,
                        address,
                        color: true,
                        paper: vec!["iso_a4_210x297mm"],
                        ..Printer::default()
                    });
                }
                let printer = self.printers.iter_mut().find(|printer| printer.id == id);
                let printer = printer.ok_or(NOT_FOUND)?;
                if let Some(address) = text("device-uri").filter(|_| !is_new) {
                    printer.address = address;
                }
                if let Some(name) = text("printer-info") {
                    printer.name = name;
                }
                if let Some(place) = text("printer-location") {
                    printer.place = place;
                }
            }
            op::PRINT_JOB => {
                at.ok_or(NOT_FOUND)?;
                self.files.push(document.to_vec());
                self.orders.extend(request.of(tag::JOB).next().cloned());
                let title = begin.text("job-name").unwrap_or_default().to_owned();
                let pages = document.windows(12).filter(|part| part == b"/Type /Page ");
                let number = self.print(&id, &title, Some((pages.count() as i32).max(1)));
                self.go_on();
                let number = Attribute::number(tag::INTEGER, "job-id", number);
                return Ok(vec![Group::new(tag::JOB, [number])]);
            }
            WISH => {
                let words = begin.text("doma-wish").unwrap_or_default().to_owned();
                if !self.wish(&words) {
                    return Err(0x0400);
                }
            }
            op::PAUSE_PRINTER | op::RESUME_PRINTER => {
                self.printers[at.ok_or(NOT_FOUND)?].paused = request.code == op::PAUSE_PRINTER;
                for job in &mut self.jobs {
                    if job.printer == id && job.state == 5 && request.code == op::PAUSE_PRINTER {
                        job.state = 3;
                    }
                }
            }
            op::DELETE_PRINTER => {
                self.printers.remove(at.ok_or(NOT_FOUND)?);
                self.jobs.retain(|job| job.printer != id);
            }
            op::SET_DEFAULT => self.default = self.printers[at.ok_or(NOT_FOUND)?].id.clone(),
            op::CANCEL_JOBS => {
                let jobs = self.jobs.iter_mut();
                jobs.filter(|job| job.printer == id && job.state < 7)
                    .for_each(|job| job.state = 7);
            }
            _ => return Err(0x0501),
        }
        self.go_on();
        Ok(Vec::new())
    }

    /// What a printer with this description is called, if its driver is in the system.
    fn described(&self, name: &str) -> Option<String> {
        let mut models = drivers::models().iter();
        let model = models.find(|model| model.description().as_deref() == Some(name))?;
        let driver = model.driver()?.name();
        let is_there = self.drivers.iter().any(|one| one == driver);
        is_there.then(|| format!("{} {}, 2.0.0", model.maker, model.name))
    }

    fn about(&self, printer: &Printer) -> Group {
        let text = |name: &str, value: &str| Attribute::text(tag::TEXT, name, value);
        let prints = self
            .jobs
            .iter()
            .any(|job| job.printer == printer.id && job.state == 5);
        let state = match (printer.paused, prints) {
            (true, _) => 5,
            (_, true) => 4,
            _ => 3,
        };
        let mut reasons: Vec<&str> = printer.reasons.iter().map(String::as_str).collect();
        if printer.paused {
            reasons.push("paused");
        }
        if reasons.is_empty() {
            reasons.push("none");
        }
        let is_default = i32::from(printer.id == self.default) * 0x0002_0000;
        let sides: &[&str] = match printer.both_sides {
            true => &["one-sided", "two-sided-long-edge"],
            false => &["one-sided"],
        };
        let mut all = vec![
            Attribute::text(tag::NAME, "printer-name", printer.id.as_str()),
            text("printer-info", &printer.name),
            text("printer-location", &printer.place),
            text("printer-make-and-model", &printer.model),
            text("printer-state-message", printer.message),
            Attribute::text(tag::URI, "device-uri", printer.address.as_str()),
            Attribute::number(tag::ENUM, "printer-state", state),
            Attribute::texts(tag::KEYWORD, "printer-state-reasons", reasons),
            Attribute::number(tag::ENUM, "printer-type", 0x1000 | is_default),
            Attribute::flag("color-supported", printer.color),
            Attribute::texts(tag::KEYWORD, "sides-supported", sides.iter().copied()),
            Attribute::texts(
                tag::KEYWORD,
                "media-supported",
                printer.paper.iter().copied(),
            ),
        ];
        let a4 = printer.paper.iter().find(|name| name.starts_with("iso_a4"));
        if let Some(usual) = a4.or(printer.paper.last()) {
            all.push(Attribute::text(tag::KEYWORD, "media-default", *usual));
        }
        for (side, edge) in [
            ("top", 300),
            ("right", 300),
            ("bottom", printer.edge.max(300)),
            ("left", 300),
        ] {
            let name = format!("media-{side}-margin-supported");
            let edges = [0, edge, edge + 200].map(crate::ipp::Value::Number);
            all.push(Attribute::new(tag::INTEGER, &name, edges));
        }
        if let Some(percent) = printer.toner {
            all.extend([
                Attribute::text(tag::NAME, "marker-names", "Black Cartridge HP CF259A"),
                Attribute::text(tag::KEYWORD, "marker-types", "toner-cartridge"),
                Attribute::number(tag::INTEGER, "marker-levels", percent),
            ]);
        }
        Group::new(tag::PRINTER, all)
    }
}

fn about_job(job: &Job) -> Group {
    let printer = format!("ipp://localhost/printers/{}", job.printer);
    let number = |name: &str, value| Attribute::number(tag::INTEGER, name, value);
    let mut all = vec![
        number("job-id", job.number),
        Attribute::text(tag::URI, "job-printer-uri", printer),
        Attribute::text(tag::NAME, "job-name", job.title.as_str()),
        Attribute::number(tag::ENUM, "job-state", job.state),
        number("job-impressions-completed", job.printed),
        number("job-k-octets", job.kilobytes),
        number("time-at-creation", job.since),
        number("time-at-processing", job.begun),
    ];
    all.extend(job.pages.map(|pages| number("job-impressions", pages)));
    Group::new(tag::JOB, all)
}

/// The service. It ends with the last of its clones, or with the runtime.
#[derive(Debug, Clone)]
pub struct FakeCups {
    world: Arc<Mutex<World>>,
    changes: watch::Sender<u64>,
}

impl FakeCups {
    /// Begins to listen, in the runtime that this is called in.
    pub fn serve(socket: &Path, world: World) -> io::Result<FakeCups> {
        let _ = std::fs::remove_file(socket);
        let listener = UnixListener::bind(socket)?;
        let service = FakeCups {
            world: Arc::new(Mutex::new(world)),
            changes: watch::Sender::new(0),
        };
        let (world, changes) = (Arc::downgrade(&service.world), service.changes.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let Some(world) = world.upgrade() else { return };
                let service = FakeCups {
                    world,
                    changes: changes.clone(),
                };
                tokio::spawn(async move { service.answer(stream).await });
            }
        });
        Ok(service)
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Changes the world, and says so.
    pub fn change(&self, change: impl FnOnce(&mut World)) {
        change(&mut self.world());
        self.changes.send_modify(|count| *count += 1);
    }

    pub fn wish(&self, words: &str) {
        self.change(|world| assert!(world.wish(words), "nobody knows how to {words}"));
    }

    /// Counts the changes. The real service says each of them on the system bus.
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    async fn answer(&self, stream: UnixStream) -> io::Result<()> {
        let mut stream = BufReader::new(stream);
        let (mut length, mut knows_who) = (0, false);
        loop {
            let mut line = String::new();
            stream.read_line(&mut line).await?;
            let line = line.trim_end().to_ascii_lowercase();
            if let Some(value) = line.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap_or(0);
            }
            knows_who |= line.starts_with("authorization: peercred ");
            if line.is_empty() {
                break;
            }
        }
        let mut body = vec![0; length];
        stream.read_exact(&mut body).await?;
        let mut reader = Reader::default();
        let _ = reader.read(&body);
        let document = body
            .windows(5)
            .position(|part| part == b"%PDF-")
            .map_or(&[][..], |at| &body[at..]);
        let request = reader.so_far().cloned().unwrap_or_default();
        let (manners, thinks) = {
            let mut world = self.world();
            world.asked.push(request.code);
            (world.manners, world.thinks)
        };
        tokio::time::sleep(thinks).await;
        match manners {
            Manners::Silent if request.code != WISH => {
                return std::future::pending().await;
            }
            Manners::Babbles if request.code != WISH => {
                let nonsense = b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\nHello there!";
                return stream.write_all(nonsense).await;
            }
            _ => {}
        }
        if !knows_who {
            let refused = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n";
            return stream.write_all(refused).await;
        }
        if request.code == op::GET_DEVICES {
            return self.find(&mut stream).await;
        }
        let answer = match manners {
            Manners::Refuses(code) if request.code != WISH => Err(code),
            _ => self.world().answer(&request, document),
        };
        let mut message = Message::request(*answer.as_ref().err().unwrap_or(&0));
        message.groups.extend(answer.unwrap_or_default());
        let body = message.write();
        let head = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        let end = match manners {
            Manners::BreaksOff if request.code != WISH => body.len() / 2,
            _ => body.len(),
        };
        stream.write_all(head.as_bytes()).await?;
        stream.write_all(&body[..end]).await?;
        let only_asks = [
            op::GET_PRINTERS,
            op::GET_JOBS,
            op::GET_JOB_ATTRIBUTES,
            op::GET_SUBSCRIPTIONS,
            op::CREATE_PRINTER_SUBSCRIPTIONS,
        ];
        if !only_asks.contains(&request.code) {
            self.changes.send_modify(|count| *count += 1);
        }
        Ok(())
    }

    /// One device after the other, each in a chunk of its own, as the real service does.
    async fn find(&self, stream: &mut BufReader<UnixStream>) -> io::Result<()> {
        let devices = self.world().devices.clone();
        let mut whole = Message::request(0);
        let groups = devices.iter().map(|device| {
            Group::new(
                tag::PRINTER,
                [
                    Attribute::text(tag::KEYWORD, "device-class", "network"),
                    Attribute::text(tag::TEXT, "device-info", device.name),
                    Attribute::text(tag::TEXT, "device-make-and-model", device.model),
                    Attribute::text(tag::URI, "device-uri", device.address),
                    Attribute::text(tag::TEXT, "device-id", device.id),
                    Attribute::text(tag::TEXT, "device-location", device.place),
                ],
            )
        });
        let head = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n";
        stream.write_all(head).await?;
        let mut sent = 0;
        for group in groups.map(Some).chain([None]) {
            let is_last = group.is_none();
            whole.groups.extend(group);
            let mut bytes = whole.write();
            if !is_last {
                bytes.pop();
            }
            let part = &bytes[sent..];
            let size = format!("{:x}\r\n", part.len());
            stream.write_all(size.as_bytes()).await?;
            stream.write_all(part).await?;
            stream.write_all(b"\r\n").await?;
            stream.flush().await?;
            sent = bytes.len();
        }
        stream.write_all(b"0\r\n\r\n").await
    }
}

/// Sends a wish to the made-up service behind this socket, see [`World::wish`].
pub async fn wish(cups: &Cups, words: &str) -> Result<(), Trouble> {
    let request = Message::request(WISH).with(Attribute::text(tag::TEXT, "doma-wish", words));
    let answer = http::ask(cups.socket(), "doma", "/", &request, &[], |_| {}).await?;
    match answer.code {
        0 => Ok(()),
        _ => Err(Trouble::Refused),
    }
}

/// For tests that compare what a printer can do.
pub const PAPER: [Paper; 3] = [Paper::A4, Paper::A5, Paper::Letter];
