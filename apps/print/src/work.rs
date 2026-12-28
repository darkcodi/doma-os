//! Everything that takes a while or is outside of the window: reading what is printed, making its pages, and the printers.

use crate::app::Msg;
use crate::choice::{self, Memory};
use doma_bus::SessionProxy;
use doma_pages::{Form, Maker, Page, Pdf, Turned};
use doma_printing::window::{Content as Wanted, path_of};
use doma_printing::{Changes, Cups, Order, Paper, Trouble};
use doma_toolkit::{Cx, Picture, Sender, Size, resize};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::ops::Range;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;

/// Most pixels of a picture that are printed. On A4, that is more than 600 for each inch.
const PIXELS: u64 = 48_000_000;
/// No side of a picture in the window is longer than this, at any scale.
const SEEN: u32 = 1400;

/// What is printed, once it is there.
#[derive(Clone)]
pub enum Content {
    Text(Arc<Text>),
    Picture {
        whole: Arc<Picture>,
        /// The same, just large enough for the window.
        small: Arc<Picture>,
    },
}

pub struct Text {
    pub all: String,
    pub selected: Option<Range<usize>>,
    pub even: bool,
}

impl Text {
    pub fn part(&self, only_selected: bool) -> &str {
        let selected = self.selected.clone().filter(|_| only_selected);
        selected.map_or(&self.all, |range| &self.all[range])
    }
}

/// How a file is chosen: with this name to begin with, for the window with this handle. `None` if somebody has cancelled.
pub type Choose = Arc<dyn Fn(String, String) -> Result<Option<PathBuf>, String> + Send + Sync>;
/// Opens another app of Doma at an address.
pub type Open = Arc<dyn Fn(&'static str, &'static str) + Send + Sync>;
/// Where the text or the pixels come from.
pub type Source = Arc<Mutex<dyn Read + Send>>;

/// The computer around the window. Tests have one of their own.
#[derive(Clone)]
pub struct Desk {
    pub cups: Cups,
    pub memory: Option<PathBuf>,
    /// What people use where this computer is, for whoever has no printer that says it.
    pub paper: Paper,
    pub from: Source,
    pub choose: Choose,
    pub open: Open,
    /// Says to the app that the window is gone.
    pub gone: Arc<dyn Fn() + Send + Sync>,
}

impl Desk {
    pub fn here() -> Desk {
        Desk {
            cups: Cups::here(),
            memory: Memory::place(),
            paper: usual_paper(),
            from: Arc::new(Mutex::new(std::io::stdin())),
            choose: Arc::new(|name, window| choose(&name, &window)),
            open: Arc::new(open),
            gone: Arc::new(|| {
                let mut to = std::io::stdout();
                // The app may be closed already.
                let _ = to.write_all(doma_printing::window::GONE.as_bytes());
                let _ = to.flush();
            }),
        }
    }

    /// Follows the printers, with [`Msg::Look`]. Nothing asks again and again: the print service says when something changes,
    /// and `again` is for when there was none.
    pub fn follow(&self, again: Arc<Notify>, cx: &mut Cx<Msg>) {
        let cups = self.cups.clone();
        cx.listen(|sender| async move { look_at_changes(&cups, &again, &sender).await });
    }
}

/// Letter in North America and a few other countries, and A4 everywhere else.
fn usual_paper() -> Paper {
    let named = ["LC_ALL", "LC_PAPER", "LANG"].map(std::env::var);
    let named = named.into_iter().flatten().find(|name| !name.is_empty());
    let country = named.as_deref().and_then(|name| name.split_once('_'));
    let country = country.and_then(|(_, rest)| rest.get(..2));
    match country {
        Some("US" | "CA" | "MX" | "PH" | "CL" | "CO" | "VE" | "PR") => Paper::Letter,
        _ => Paper::A4,
    }
}

async fn look_at_changes(cups: &Cups, again: &Notify, sender: &Sender<Msg>) {
    let (mut last, mut changes) = (None, None);
    loop {
        // The first look comes first, because the window waits for it.
        let look = Some(cups.look().await);
        let is_new = look != last;
        if is_new && let Some(look) = look.clone() {
            sender.send(Msg::Look(look));
        }
        last = look;
        if changes.is_none()
            && let Ok(new) = Changes::of(cups).await
        {
            changes = Some(new);
            // Something may have happened before that.
            continue;
        }
        let heard = async {
            match &mut changes {
                Some(changes) => changes.next(is_new).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            goes_on = heard => if !goes_on {
                changes = None;
                again.notified().await;
            },
            () = again.notified() => {}
        }
    }
}

/// Reads what an app wants to have printed.
pub fn read(wanted: &Wanted, from: &Source) -> Result<Content, String> {
    let bytes = |count: u64| -> Result<Vec<u8>, String> {
        let mut bytes = Vec::new();
        let mut from = from.lock().unwrap_or_else(PoisonError::into_inner);
        let read = (&mut *from).take(count).read_to_end(&mut bytes);
        let read = read.map_err(|error| error.to_string())?;
        match read as u64 == count {
            true => Ok(bytes),
            false => Err(format!("Only {read} of {count} bytes came")),
        }
    };
    let picture = match wanted {
        Wanted::Text {
            bytes: count,
            selected,
            even,
        } => {
            let all = bytes(*count)?;
            let all = String::from_utf8(all).map_err(|_| "This isn't text".to_owned())?;
            let selected = selected.clone();
            let selected =
                selected.filter(|range| !range.is_empty() && all.get(range.clone()).is_some());
            let even = *even;
            return Ok(Content::Text(Arc::new(Text {
                all,
                selected,
                even,
            })));
        }
        Wanted::Pixels { width, height } => {
            let count = u64::from(*width) * u64::from(*height);
            if count == 0 || count > 200_000_000 {
                return Err(format!("{width} x {height} isn't the size of a picture"));
            }
            let pixels = bytes(count * 4)?;
            let pixels = pixels.as_chunks::<4>().0.to_vec();
            Picture {
                width: *width,
                height: *height,
                pixels: pixels.into(),
            }
        }
        Wanted::File { path, turned } => {
            let file = path_of(path);
            let shown =
                doma_pictures::whole(&file, PIXELS).map_err(|problem| problem.to_string())?;
            let level = shown.levels[0];
            turn(shown.pixels(&level), (level.width, level.height), *turned)
        }
    };
    let whole = Arc::new(picture);
    let longest = whole.width.max(whole.height);
    let small = match longest > SEEN {
        true => {
            let side = |side: u32| (side * SEEN / longest).max(1) as i32;
            Arc::new(resize(
                &whole,
                Size::new(side(whole.width), side(whole.height)),
            ))
        }
        false => whole.clone(),
    };
    Ok(Content::Picture { whole, small })
}

/// The picture, turned so many quarters to the right.
fn turn(pixels: &[[u8; 4]], (width, height): (u32, u32), quarters: u8) -> Picture {
    let (across, down) = match quarters % 2 {
        0 => (width, height),
        _ => (height, width),
    };
    let from = |x: u32, y: u32| match quarters % 4 {
        0 => (x, y),
        1 => (y, height - 1 - x),
        2 => (width - 1 - x, height - 1 - y),
        _ => (width - 1 - y, x),
    };
    let places = (0..down).flat_map(|y| (0..across).map(move |x| (x, y)));
    let turned = places.map(|(x, y)| {
        let (x, y) = from(x, y);
        pixels[y as usize * width as usize + x as usize]
    });
    Picture {
        width: across,
        height: down,
        pixels: turned.collect(),
    }
}

/// What the pages are made of.
#[derive(Clone)]
pub struct Job {
    pub content: Content,
    pub form: Form,
    pub title: String,
    pub only_selected: bool,
    /// Only these, by their numbers.
    pub pages: Option<Vec<(usize, usize)>>,
    /// A picture in its own size.
    pub own_size: bool,
}

/// All pages as a PDF.
pub fn pdf<W: Write>(job: &Job, to: W, turned: Turned) -> Result<W, String> {
    let said = |error: std::io::Error| error.to_string();
    let mut pdf = Pdf::new(to, &job.title, turned).map_err(said)?;
    match &job.content {
        Content::Picture { whole, .. } => {
            let page = Page::with_picture(&job.form, whole.clone(), job.own_size);
            pdf.page(&page).map_err(said)?;
        }
        Content::Text(text) => {
            let last = job.pages.iter().flatten().map(|(_, to)| *to).max();
            let (mut done, mut count, mut is_empty) = (Ok(()), 0, true);
            Maker::new()?.each(text.part(job.only_selected), &job.form, |number, page| {
                let is_wanted = |pages: &Vec<_>| choice::has(pages, number);
                if job.pages.as_ref().is_none_or(is_wanted) {
                    done = pdf.page(&page);
                    is_empty = false;
                }
                count = number;
                done.is_ok() && last.is_none_or(|last| number < last)
            });
            done.map_err(said)?;
            // Nobody had counted them yet when the button was pressed.
            if is_empty {
                return Err(match count {
                    1 => "It has only 1 page.".into(),
                    _ => format!("It has only {count} pages."),
                });
            }
        }
    }
    pdf.finish().map_err(said)
}

/// Makes the pages and hands them to the print service.
pub async fn print(cups: Cups, job: Job, order: Order) -> Result<(), String> {
    let made = tokio::task::spawn_blocking(move || pdf(&job, Vec::new(), Turned::Upright)).await;
    let made = made.map_err(|error| error.to_string())??;
    let sent = cups.print(&order, &made).await;
    sent.map(drop).map_err(|trouble| match trouble {
        Trouble::NotFound => "The printer isn't there any more.".to_owned(),
        _ => doma_printing::words::trouble(trouble).to_owned(),
    })
}

/// Makes the pages and saves them. An older file with this name is there until the new one is whole.
pub fn save(job: &Job, file: &Path) -> Result<(), String> {
    let bytes = pdf(job, Vec::new(), Turned::No)?;
    choice::write(file, &bytes).map_err(|error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => "Nobody may write there.".to_owned(),
        std::io::ErrorKind::StorageFull => "The disk is full.".to_owned(),
        _ => {
            tracing::warn!("{} can't be written: {error}", file.display());
            "The disk doesn't take it.".to_owned()
        }
    })
}

fn choose(name: &str, window: &str) -> Result<Option<PathBuf>, String> {
    choose_with(name, |name| dialog(name, window))
}

/// Whoever types a name without an ending gets one. If there is such a file already, the dialog comes once more with the whole
/// name, because it has only asked whether the other one may be replaced.
fn choose_with(
    name: &str,
    mut dialog: impl FnMut(&str) -> Result<Option<PathBuf>, String>,
) -> Result<Option<PathBuf>, String> {
    let mut name = name.to_owned();
    loop {
        let Some(mut file) = dialog(&name)? else {
            return Ok(None);
        };
        let ending = file.extension().unwrap_or_default();
        if ending.eq_ignore_ascii_case("pdf") {
            return Ok(Some(file));
        }
        file.as_mut_os_string().push(".pdf");
        if file.symlink_metadata().is_err() {
            return Ok(Some(file));
        }
        name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
    }
}

/// The dialog for files, in a process of its own. `doma_portal::dialogs::Request` reads the question.
fn dialog(name: &str, window: &str) -> Result<Option<PathBuf>, String> {
    let own = doma_beside::program().map_err(|error| error.to_string())?;
    let mut dialog = Command::new(own.with_file_name("doma-portal"))
        .arg("dialog")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("the dialog doesn't start: {error}"))?;
    if let Some(mut to) = dialog.stdin.take() {
        let _ = to.write_all(format!("{}\n", question(name, window)).as_bytes());
    }
    let answer = dialog
        .wait_with_output()
        .map_err(|error| error.to_string())?;
    answered(&answer.stdout).ok_or_else(|| "the dialog ended without an answer".into())
}

pub fn question(name: &str, window: &str) -> Value {
    json!({
        "dialog": "files",
        "asking": { "id": "print", "name": "Print", "window": format!("wayland:{window}") },
        "title": "Save as PDF",
        "accept": "Save",
        "purpose": { "save": { "name": name } },
        "filters": [{ "name": "PDF files (*.pdf)", "patterns": [{ "glob": "*.pdf" }] }],
        "filter": 0,
    })
}

pub fn answered(line: &[u8]) -> Option<Option<PathBuf>> {
    let answer: Value = serde_json::from_slice(line.trim_ascii()).ok()?;
    if answer["answer"] == "no" {
        return Some(None);
    }
    let address = answer
        .get("files")?
        .get(0)?
        .as_str()?
        .strip_prefix("file://")?;
    let mut bytes = Vec::new();
    let mut rest = address.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let code = after.get(..2).filter(|_| byte == b'%');
        let code = code.and_then(|code| u8::from_str_radix(str::from_utf8(code).ok()?, 16).ok());
        bytes.push(code.unwrap_or(byte));
        rest = &after[if code.is_some() { 2 } else { 0 }..];
    }
    Some(Some(std::ffi::OsString::from_vec(bytes).into()))
}

fn open(app: &'static str, address: &'static str) {
    let ask = async {
        let bus = zbus::Connection::session().await?;
        let what: &[&str] = if address.is_empty() { &[] } else { &[address] };
        SessionProxy::new(&bus).await?.open(app, what, "").await
    };
    let _runtime = doma_toolkit::enter_runtime();
    let handle = tokio::runtime::Handle::current();
    let opened = handle.block_on(tokio::time::timeout(Duration::from_secs(10), ask));
    if !matches!(opened, Ok(Ok(_))) {
        tracing::warn!("{app} can't be opened: {opened:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_portal::dialogs::{Answer, Purpose, Request};

    #[test]
    fn a_picture_turns_to_the_right() {
        // 1 2 3
        // 4 5 6
        let pixels: Vec<[u8; 4]> = (1..=6).map(|at| [at, 0, 0, 255]).collect();
        let turned = |quarters| {
            let picture = turn(&pixels, (3, 2), quarters);
            let all: Vec<u8> = picture.pixels.iter().map(|pixel| pixel[0]).collect();
            (picture.width, all)
        };
        assert_eq!(turned(0), (3, vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(turned(1), (2, vec![4, 1, 5, 2, 6, 3]));
        assert_eq!(turned(2), (3, vec![6, 5, 4, 3, 2, 1]));
        assert_eq!(turned(3), (2, vec![3, 6, 2, 5, 1, 4]));
    }

    #[test]
    fn the_dialog_for_files_understands_the_question_and_is_understood() {
        let request = serde_json::from_value(question("a \"b\".pdf", "x")).unwrap();
        let Request::Files(asked) = request else {
            panic!("another question")
        };
        let name = "a \"b\".pdf".to_owned();
        assert_eq!(asked.purpose, Purpose::Save { name });
        let answer = |name: &str| {
            let files = vec![PathBuf::from(name)];
            let answer = Answer::Files {
                files,
                filter: None,
                choices: Vec::new(),
            };
            answered(&serde_json::to_vec(&answer).unwrap()).unwrap()
        };
        assert_eq!(
            answer("/home/ana/Ü 1.PDF"),
            Some("/home/ana/Ü 1.PDF".into())
        );
        assert_eq!(
            answered(&serde_json::to_vec(&Answer::No).unwrap()),
            Some(None)
        );
        assert_eq!(answered(b"nonsense"), None);
    }

    #[test]
    fn a_name_gets_its_ending_and_no_file_is_replaced_unasked() {
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        let choose = |typed: &[&str]| {
            let (mut typed, mut asked) = (typed.iter(), Vec::new());
            let chosen = choose_with("a.pdf", |name| {
                asked.push(name.to_owned());
                Ok(typed.next().map(|name| place(name)))
            });
            (chosen.unwrap(), asked.join(", "))
        };
        assert_eq!(choose(&["b.PDF"]), (Some(place("b.PDF")), "a.pdf".into()));
        assert_eq!(choose(&["v1.2"]), (Some(place("v1.2.pdf")), "a.pdf".into()));
        std::fs::write(place("v1.2.pdf"), "old").unwrap();
        // The dialog asks whether that one may be replaced, once it has its whole name.
        let twice = "a.pdf, v1.2.pdf".to_owned();
        assert_eq!(choose(&["v1.2"]), (None, twice.clone()));
        let yes = choose(&["v1.2", "v1.2.pdf"]);
        assert_eq!(yes, (Some(place("v1.2.pdf")), twice));
    }

    #[test]
    fn a_text_without_the_wanted_page_makes_no_empty_file() {
        let setup = choice::Setup {
            paper: Paper::A4,
            lies: false,
            margins: choice::Margins::Normal,
            head: true,
            foot: true,
        };
        let job = |pages| Job {
            content: Content::Text(Arc::new(Text {
                all: "one line\n".into(),
                selected: None,
                even: false,
            })),
            form: setup.form(None, Some("a.txt"), false),
            title: "a.txt".into(),
            only_selected: false,
            pages: Some(pages),
            own_size: false,
        };
        assert!(pdf(&job(vec![(1, 9)]), Vec::new(), Turned::No).is_ok());
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a.pdf");
        std::fs::write(&file, "old").unwrap();
        let why = save(&job(vec![(7, 9)]), &file).unwrap_err();
        assert_eq!(why, "It has only 1 page.");
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
    }

    #[test]
    fn what_comes_has_to_be_what_was_promised() {
        let source = |bytes: &'static [u8]| -> Source { Arc::new(Mutex::new(bytes)) };
        let text = |bytes, selected| Wanted::Text {
            bytes,
            selected,
            even: false,
        };
        assert!(read(&text(9, None), &source(b"short")).is_err());
        assert!(read(&text(2, None), &source(b"\xff\xfe")).is_err());
        let Ok(Content::Text(there)) = read(&text(5, Some(0..99)), &source(b"short")) else {
            panic!()
        };
        assert_eq!((there.selected.clone(), there.part(true)), (None, "short"));
        let huge = Wanted::Pixels {
            width: u32::MAX,
            height: u32::MAX,
        };
        assert!(read(&huge, &source(b"")).is_err());
    }
}
