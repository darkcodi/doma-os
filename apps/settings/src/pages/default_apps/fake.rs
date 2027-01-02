//! Apps that exist only in memory: those of the approved picture, and ChatGPT, which can open web addresses, too.

use super::{Installed, Opens, Source, Tell};
use doma_taskbar::installed::Opener;
use doma_taskbar::model::apps::{App, Icon, Kind};
use std::pin::Pin;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct World {
    installed: Installed,
    opens: Opens,
    tell: Vec<Tell>,
    /// How many kinds somebody asked about, each time.
    asked: Vec<usize>,
}

#[derive(Clone)]
pub struct Apps(Arc<Mutex<World>>);

pub fn app(id: &str, name: &str, icon: &str, kinds: &[&str]) -> Opener {
    Opener {
        app: App {
            id: id.into(),
            name: name.into(),
            icon: Icon::look(icon),
            class: None,
            hidden: false,
            kind: (icon == "firefox" || icon == "browser").then_some(Kind::Browser),
            group: None,
        },
        kinds: kinds.iter().map(|kind| (*kind).to_owned()).collect(),
        takes_files: !matches!(id, "claude" | "chatgpt"),
        in_terminal: false,
    }
}

const WEB: [&str; 4] = [
    "text/html",
    "application/xhtml+xml",
    "x-scheme-handler/http",
    "x-scheme-handler/https",
];

impl Default for Apps {
    fn default() -> Apps {
        let links = ["x-scheme-handler/http", "x-scheme-handler/https"];
        let telegram = "org.telegram.desktop";
        let word = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
        let apps = vec![
            app("chatgpt", "ChatGPT", "app", &links),
            app("chromium", "Chromium", "browser", &WEB),
            app("claude", "Claude", "app", &["x-scheme-handler/claude"]),
            app(
                "firefox",
                "Firefox",
                "firefox",
                &[&WEB[..], &["application/pdf"]].concat(),
            ),
            app(
                "gimp",
                "GIMP",
                "gimp",
                &["image/png", "image/jpeg", "image/x-xcf"],
            ),
            app("mail", "Mail", "mail", &["x-scheme-handler/mailto"]),
            app(
                "notepad",
                "Notepad",
                "notepad",
                &["text/plain", "text/markdown"],
            ),
            app(telegram, "Telegram", "app", &["x-scheme-handler/tg"]),
            app(
                "viewer",
                "Picture Viewer",
                "viewer",
                &["image/png", "image/jpeg", "image/webp"],
            ),
            app("writer", "LibreOffice Writer", "app", &[word, "text/plain"]),
        ];
        let opens = [
            ("x-scheme-handler/http", "firefox"),
            ("x-scheme-handler/https", "firefox"),
            ("text/html", "firefox"),
            ("application/xhtml+xml", "firefox"),
            ("application/pdf", "firefox"),
            ("x-scheme-handler/mailto", "mail"),
            ("x-scheme-handler/claude", "claude"),
            ("x-scheme-handler/tg", telegram),
            ("text/plain", "notepad"),
            ("text/markdown", "notepad"),
            ("text/x-log", "notepad"),
            ("image/png", "viewer"),
            ("image/jpeg", "viewer"),
            ("image/webp", "viewer"),
            ("image/x-xcf", "gimp"),
            (word, "writer"),
        ];
        let endings = [
            ("application/pdf", ".pdf"),
            (word, ".docx"),
            ("image/png", ".png"),
            ("image/jpeg", ".jpg .jpeg .jfif"),
            ("image/webp", ".webp"),
            ("image/x-xcf", ".xcf"),
            ("text/html", ".html .htm"),
            ("application/xhtml+xml", ".xhtml .xht"),
            ("text/markdown", ".md .markdown"),
            ("text/plain", ".txt"),
        ];
        let endings = endings.map(|(kind, all)| {
            let all = all.split(' ').map(str::to_owned).collect();
            (kind.to_owned(), all)
        });
        let world = World {
            installed: Installed {
                apps,
                endings: endings.into(),
                ..Installed::default()
            },
            opens: opens.map(|(kind, app)| (kind.into(), app.into())).into(),
            ..World::default()
        };
        Apps(Arc::new(Mutex::new(world)))
    }
}

impl Apps {
    /// Changes something, as an installation does, and tells of it.
    pub fn change(&self, change: impl FnOnce(&mut Installed, &mut Opens)) {
        let tell = {
            let world = &mut *self.0.lock().unwrap();
            change(&mut world.installed, &mut world.opens);
            world.tell.clone()
        };
        tell.iter().for_each(|tell| tell());
    }

    pub fn asked(&self) -> Vec<usize> {
        self.0.lock().unwrap().asked.clone()
    }
}

impl Source for Apps {
    fn installed(&self) -> Installed {
        self.0.lock().unwrap().installed.clone()
    }

    fn opens(&self, kinds: &[String]) -> Opens {
        let world = &mut *self.0.lock().unwrap();
        world.asked.push(kinds.len());
        let known = |kind: &String| Some((kind.clone(), world.opens.get(kind)?.clone()));
        kinds.iter().filter_map(known).collect()
    }

    fn watch(&self, tell: Tell) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        self.0.lock().unwrap().tell.push(tell.clone());
        Box::pin(async move {
            tell();
            std::future::pending().await
        })
    }
}
