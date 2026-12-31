//! The page in Firefox, and the hands of somebody who uses it. What they click and type comes from the virtual screen, as from a real mouse
//! and a real keyboard.

use anyhow::{Context, Result, bail};
use doma_screens::Client;
use doma_screens::protocol::{Action, Node, Outcome, Rect, Target, Until, Window};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

/// In which something has to happen.
const PATIENCE: Duration = Duration::from_secs(60);

/// Something in this window.
pub fn target(window: &str, id: &str) -> Target {
    Target {
        window: Some(window.into()),
        id: Some(id.into()),
        ..Target::default()
    }
}

/// Where a control of Doma is, as `doma screen` calls it. A window that has the keyboard needs no name.
fn on_doma(id: &str) -> Target {
    let balloon = || {
        let number = id
            .strip_prefix("notifications.action.")?
            .split('.')
            .next()?;
        Some(format!("notifications.{number}"))
    };
    let window = match id.starts_with("keys-desk.") {
        true => Some("keys-list".to_owned()),
        false => balloon(),
    };
    Target {
        window,
        id: Some(id.into()),
        ..Target::default()
    }
}

pub struct Page {
    screen: Client,
    lines: BufReader<UnixStream>,
    port: u64,
    /// `http://localhost:4711`
    site: String,
    /// Which one it is.
    page: String,
    /// Where the page begins on the screen. A page doesn't know that, so the first movement of the pointer tells.
    corner: Option<(f64, f64)>,
}

impl Page {
    /// With `out`, there is a picture if no page comes.
    pub fn connect(control: &Path, out: Option<&str>) -> Result<Page> {
        let end = Instant::now() + Duration::from_secs(90);
        let lines = loop {
            match UnixStream::connect(control) {
                Ok(stream) => break BufReader::new(stream),
                Err(why) if Instant::now() > end => bail!("Firefox never came: {why}"),
                Err(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        };
        let screen = std::env::var("DOMA_SCREEN_SOCKET").context("no virtual screen")?;
        let mut page = Page {
            screen: Client::connect(Path::new(&screen))?,
            lines,
            port: 0,
            site: String::new(),
            page: String::new(),
            corner: None,
        };
        let came = page.waits_for_another();
        if let (Err(_), Some(out)) = (&came, out) {
            page.picture(&format!("{out}/no-page.png"))?;
        }
        came?;
        let site = page.script("return location.origin")?;
        page.site = site.as_str().context("no site")?.into();
        Ok(page)
    }

    pub fn site(&self) -> &str {
        &self.site
    }

    pub fn port(&self) -> u64 {
        self.port
    }

    fn say(&mut self, line: Value) -> Result<Value> {
        writeln!(self.lines.get_mut(), "{line}")?;
        let mut answer = String::new();
        self.lines.read_line(&mut answer)?;
        let mut answer: Value = serde_json::from_str(&answer).context("the site has gone")?;
        self.page = answer["page"].as_str().unwrap_or_default().into();
        self.port = answer["port"].as_u64().unwrap_or_default();
        if let Some(why) = answer["error"].as_str() {
            bail!("{why}");
        }
        Ok(answer["value"].take())
    }

    pub fn waits_for_another(&mut self) -> Result<()> {
        let before = self.page.clone();
        self.say(json!({ "after": before }))?;
        if self.page == before {
            bail!("no other page came after {before}");
        }
        self.until("document.readyState === 'complete'")?;
        self.is_drawn()
    }

    /// Firefox ignores what somebody clicks in a page that they can't have seen yet.
    pub fn is_drawn(&mut self) -> Result<()> {
        self.script(
            "let drawn = 0; await new Promise((done) => { const next = () => ++drawn > 10 ? setTimeout(done, 300) : requestAnimationFrame(next); next(); })",
        )
        .map(drop)
    }

    pub fn go(&mut self, path: &str) -> Result<()> {
        let address = format!("{}/{path}", self.site);
        self.script(&format!(
            "setTimeout(() => location.href = '{address}', 20)"
        ))?;
        self.waits_for_another()
    }

    /// Another window can stand somewhere else.
    pub fn is_new(&mut self) {
        self.corner = None;
    }

    /// Runs in the page.
    pub fn script(&mut self, js: &str) -> Result<Value> {
        self.say(json!({ "js": js }))
    }

    pub fn until(&mut self, what: &str) -> Result<()> {
        self.eventually(what, |page| {
            Ok(page.script(&format!("return Boolean({what})"))? == json!(true))
        })
    }

    pub fn eventually(
        &mut self,
        what: &str,
        mut is_so: impl FnMut(&mut Page) -> Result<bool>,
    ) -> Result<()> {
        let end = Instant::now() + PATIENCE;
        while !is_so(self)? {
            if Instant::now() > end {
                bail!("never: {what}");
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }

    // ---- The hands ----

    pub fn step(&mut self, action: Action) -> Result<Outcome> {
        self.screen
            .step(action)
            .map_err(|why| anyhow::anyhow!("{why}"))
    }

    pub fn window(&mut self) -> Result<Window> {
        let mut windows = self
            .step(Action::Windows)?
            .windows
            .unwrap_or_default()
            .into_iter();
        // In a room, it can have the name of another app.
        let is_firefox = |window: &Window| window.title.contains("Firefox");
        windows
            .find(|window| is_firefox(window) && window.active)
            .context("Firefox isn't in front")
    }

    /// The middle of a field on the screen. `path` is what finds it, in the words of a script.
    pub fn place(&mut self, path: &str) -> Result<(f64, f64)> {
        let place = self.script(&format!("return middle({path})"))?;
        let [x, y] = [0, 1].map(|at| place[at].as_f64().unwrap_or_default());
        let (left, above) = match self.corner {
            Some(corner) => corner,
            None => self.finds_corner()?,
        };
        Ok((left + x, above + y))
    }

    fn finds_corner(&mut self) -> Result<(f64, f64)> {
        self.script("addEventListener('mousemove', (one) => window.moved = [one.clientX, one.clientY], true)")?;
        let bounds = self.window()?.bounds;
        let mut at = (
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        );
        let mut by = 9.0;
        // The first one only brings the pointer over the window, and a page that is still loading hears none.
        self.eventually("the page hears of the pointer", |page| {
            by = -by;
            at = (at.0 + by, at.1 + by);
            page.script("window.moved = null")?;
            let target = Target {
                at: Some(at),
                ..Target::default()
            };
            page.step(Action::Hover { target })?;
            std::thread::sleep(Duration::from_millis(300));
            Ok(page.script("return window.moved")? != Value::Null)
        })?;
        let moved = self.script("return window.moved")?;
        let [x, y] = [0, 1].map(|at| moved[at].as_f64().unwrap_or_default());
        Ok(*self.corner.insert((at.0 - x, at.1 - y)))
    }

    pub fn click_at(&mut self, at: (f64, f64)) -> Result<()> {
        let target = Target {
            at: Some(at),
            ..Target::default()
        };
        self.step(Action::Click {
            target,
            button: Default::default(),
            count: None,
            held: Vec::new(),
        })
        .map(drop)
    }

    pub fn click(&mut self, path: &str) -> Result<()> {
        let at = self.place(path)?;
        self.click_at(at)
    }

    pub fn press(&mut self, keys: &str) -> Result<()> {
        self.step(Action::Press { keys: keys.into() }).map(drop)
    }

    pub fn write(&mut self, text: &str) -> Result<()> {
        let (text, target) = (text.into(), None);
        self.step(Action::Type { text, target }).map(drop)
    }

    // ---- What Doma shows ----

    fn finds_one(&mut self, window: Option<String>, is_it: &dyn Fn(&Node) -> bool) -> Option<Node> {
        let all = self.step(Action::Tree { window }).ok()?.tree?;
        fn find(node: &Node, is_it: &dyn Fn(&Node) -> bool) -> Option<Node> {
            if is_it(node) {
                return Some(node.clone());
            }
            node.children.iter().find_map(|child| find(child, is_it))
        }
        find(&all, is_it)
    }

    pub fn finds(&mut self, id: &str) -> Option<Node> {
        self.finds_one(on_doma(id).window, &|node| node.id == id)
    }

    /// A button with these words in a balloon.
    pub fn finds_name(&mut self, name: &str) -> Option<Node> {
        // Whoever asks for one that isn't there waits for it, and a balloon fades after seven seconds.
        let all = self.step(Action::Windows).ok()?.windows?;
        let is_there = |number: &u32| {
            let own = format!("notifications.{number}");
            all.iter().any(|one| one.title == own || one.app == own)
        };
        let there: Vec<u32> = (1..12).filter(is_there).collect();
        there.into_iter().find_map(|number| {
            self.finds_one(Some(format!("notifications.{number}")), &|node| {
                node.role == "button" && node.name == name
            })
        })
    }

    pub fn wait(&mut self, target: Target, until: Until) -> Result<()> {
        let timeout_ms = PATIENCE.as_millis() as u64;
        self.step(Action::Wait {
            target,
            until,
            timeout_ms,
        })
        .map(drop)
    }

    /// The names of the rows, once the list is there and old enough for a click.
    pub fn list(&mut self) -> Result<Vec<String>> {
        self.wait(on_doma("keys-desk.site"), Until::default())?;
        std::thread::sleep(Duration::from_millis(550));
        let rows = (0..12).filter_map(|at| Some(self.finds(&format!("keys-desk.row.{at}"))?.name));
        Ok(rows.collect())
    }

    pub fn choose(&mut self, row: usize) -> Result<()> {
        self.click_on(&format!("keys-desk.row.{row}"))
    }

    /// The one that was used last is the first, so a name says more than a number.
    pub fn choose_name(&mut self, name: &str) -> Result<()> {
        let rows = self.list()?;
        let at = rows.iter().position(|row| row == name);
        self.choose(at.with_context(|| format!("no {name} in {rows:?}"))?)
    }

    pub fn click_on(&mut self, id: &str) -> Result<()> {
        self.click_target(on_doma(id))
    }

    pub fn click_in(&mut self, window: &str, id: &str) -> Result<()> {
        self.click_target(target(window, id))
    }

    fn click_target(&mut self, target: Target) -> Result<()> {
        self.step(Action::Click {
            target,
            button: Default::default(),
            count: None,
            held: Vec::new(),
        })
        .map(drop)
    }

    /// Whether no list comes, for as long as one would take.
    pub fn has_no_list(&mut self) -> Result<()> {
        std::thread::sleep(Duration::from_millis(900));
        match self.finds("keys-desk.site") {
            Some(site) => bail!("there is a list: {}", site.name),
            None => Ok(()),
        }
    }

    pub fn picture(&mut self, to: &str) -> Result<()> {
        self.picture_of(None, to)
    }

    /// With everything that lies over it, such as the list.
    pub fn picture_of_firefox(&mut self, to: &str) -> Result<()> {
        let window = self.window()?;
        // With its title and its edge.
        let (inside, title) = (window.bounds, window.title_bar);
        let edge = inside.x - title.x + 2.0;
        let top = title.y.min(inside.y) - 2.0;
        let whole = Rect {
            x: inside.x - edge,
            y: top,
            width: inside.width + 2.0 * edge,
            height: inside.y + inside.height + edge - top,
        };
        self.picture_of(Some(whole), to)
    }

    fn picture_of(&mut self, region: Option<Rect>, to: &str) -> Result<()> {
        let taken = self.step(Action::Capture {
            window: None,
            region,
            out: Some(to.into()),
        });
        taken.map(drop)
    }
}
