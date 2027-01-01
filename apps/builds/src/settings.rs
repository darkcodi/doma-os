//! Control Panel and Build Monitor open the same property sheet. Its wizard asks where Rust projects are built.

use crate::{Message, Monitor, Settings, outside::Action};
use doma_build_server::{BuildMode, PORT, Server, Settings as Host, Wait};
use doma_toolkit::*;

/// **Set Up Build Server**, while it is open.
#[derive(Default)]
pub(crate) struct Wizard {
    /// Remote or local. Nothing is selected until the owner does it.
    remote: Option<bool>,
    /// The second page asks for the remote server.
    second: bool,
    address: String,
    code: String,
}

impl Settings {
    /// What is on its way. A server that runs already isn't.
    pub(super) fn waits(&self) -> Option<Wait> {
        let on = |wait: &Wait| !matches!(wait, Wait::Failed(_));
        self.wait.filter(on).filter(|_| !self.is_local())
    }

    fn is_local(&self) -> bool {
        self.runs.mode_in_use() == BuildMode::Local
    }

    /// Only the local build server uses the tools, limits and permissions of this computer. A remote one has its own.
    fn pages(&self) -> &'static [&'static str] {
        if self.is_local() {
            &["General", "Build tools", "Limits", "Permissions"]
        } else {
            &["General"]
        }
    }

    /// The remote server, if the address in the wizard is still that of the one which this computer is paired with.
    fn paired(&self, wizard: &Wizard) -> Option<&Server> {
        let typed = wizard.address.trim();
        let remote = self.remote.as_ref();
        remote.filter(|server| address_text(server.address) == typed)
    }

    fn can_finish(&self, wizard: &Wizard) -> bool {
        !wizard.address.trim().is_empty()
            && (!wizard.code.trim().is_empty() || self.paired(wizard).is_some())
    }

    pub(super) fn destination(&self) -> String {
        if !self.known {
            return String::new();
        }
        match self.runs.mode_in_use() {
            BuildMode::Local => "Local build server".into(),
            BuildMode::Normal if self.runs.shared() => "Normal Cargo".into(),
            BuildMode::Normal => "Build server off".into(),
            BuildMode::Remote => self.remote.as_ref().map_or_else(
                || "Remote server unavailable".into(),
                |r| format!("Remote builds on {}", r.name),
            ),
        }
    }
}

fn address_text(address: std::net::SocketAddr) -> String {
    if address.port() == PORT {
        address.ip().to_string()
    } else {
        address.to_string()
    }
}

/// The first group of General: a picture, a sentence, what belongs to it, and what somebody can do about it.
fn told(
    cx: &ViewCx,
    picture: &str,
    title: String,
    more: impl IntoIterator<Item = View>,
    foot: Vec<View>,
) -> View {
    let sizes = &cx.look().size;
    let gap = sizes.builds.gap;
    let words = std::iter::once(paragraph(title).id("builds.where").strong())
        .chain(more)
        .chain([buttons(foot).margins(gap, 0.0, 0.0, 0.0)]);
    group(
        "builds.jobs",
        "My Cargo builds and tests",
        [row([
            icon(picture, sizes.icon).rigid(),
            column(words).gap(gap).grow(),
        ])
        .align(Align::Start)
        .gap(sizes.message.icon_gap)],
    )
}

/// The local build server is on its way, and nothing has changed yet.
fn getting_ready(settings: &Settings, wait: Wait, cx: &ViewCx) -> View {
    const TITLE: &str = "Getting the build server ready";
    let until = match (settings.runs.mode_in_use(), &settings.remote) {
        (BuildMode::Remote, Some(server)) => format!(
            "Until it is ready, your Rust projects are still built on {}.",
            server.name
        ),
        (BuildMode::Remote, None) => {
            "Until it is ready, Cargo can’t build, because the remote build server has to be paired again.".into()
        }
        _ => "Until it is ready, Cargo runs normally on this computer.".into(),
    };
    let stop = vec![button("builds.stop-wait", "Stop")];
    let bar = match wait {
        Wait::Tools(percent) => Some(percent.map(|percent| f64::from(percent) / 100.0)),
        Wait::Unmeasured => None,
        Wait::Server | Wait::Failed(_) => {
            let title = "The build server is starting".into();
            let until = paragraph(until).id("builds.until");
            return told(cx, "builds", title, [until], stop);
        }
    };
    let mut more = vec![
        paragraph(
            "Doma is downloading the compiler and its tools. The first time, this can take several minutes.",
        )
        .id("builds.where.more"),
    ];
    more.extend(bar.map(|share| progress("builds.arriving", TITLE, share)));
    let close = "You can close this window, and the download goes on.";
    more.push(paragraph(format!("{until} {close}")).id("builds.until"));
    told(cx, "builds", TITLE.into(), more, stop)
}

/// Where Rust projects are built, and the way to change that.
fn jobs(settings: &Settings, cx: &ViewCx) -> View {
    let sizes = &cx.look().size;
    let shared = settings.runs.shared();
    let (picture, title, more) = match (settings.runs.mode_in_use(), &settings.remote) {
        (BuildMode::Remote, Some(server)) => (
            "computers",
            format!("Your Rust projects are built on {}.", server.name),
            format!(
                "Its address is {}. Your files stay on this computer.",
                address_text(server.address)
            ),
        ),
        (BuildMode::Remote, None) => {
            let place = settings.preferred_remote.map_or_else(
                || "the remote build server".into(),
                |address| format!("the build server at {}", address_text(address)),
            );
            (
                "computers",
                "The remote build server has to be paired again.".into(),
                format!(
                    "This computer isn’t paired with {place}. Choose Change… and enter a one-time code. \
                     Until then, Cargo can’t build."
                ),
            )
        }
        (BuildMode::Local, _) => (
            "builds",
            "Your Rust projects use the build server on this computer.".into(),
            "It reuses compiled code, and Build Monitor shows timings.".into(),
        ),
        (BuildMode::Normal, _) if shared => (
            "terminal",
            "Your Rust projects are built without a build server.".into(),
            "Cargo runs normally on this computer. Its build server works only for other computers. To \
             stop that, clear the box below."
                .into(),
        ),
        (BuildMode::Normal, _) => (
            "terminal",
            "No build server is set up.".into(),
            "Cargo runs normally on this computer. A build server lets a faster computer do the work, or \
             reuses compiled code on this one."
                .into(),
        ),
    };
    let set_up = |words| button("builds.set-up", words).first_focus();
    // A profile that has arrived can want a server that couldn't start here.
    let off = [&settings.runs, &settings.host].map(Host::mode_in_use) == [BuildMode::Normal; 2];
    let mut foot = match off {
        true => vec![set_up("Set up…")],
        false => vec![button("builds.off", "Turn off"), set_up("Change…")],
    };
    let mut more = vec![paragraph(more).id("builds.where.more")];
    if let Some(Wait::Failed(reason)) = settings.wait {
        let (why, help) = reason.words();
        let why = format!("The local build server couldn’t start, because {why}. {help}");
        let row = row([
            icon("warning", sizes.icon_small).rigid(),
            paragraph(why).id("builds.failed").grow(),
        ]);
        more.push(row.align(Align::Start).gap(sizes.builds.gap));
        foot.insert(0, button("builds.again", "Try again"));
    }
    told(cx, picture, title, more, foot)
}

/// It belongs to the local build server. An older profile can still have it on with another choice, and then somebody has
/// to be able to turn it off.
fn incoming(settings: &Settings, cx: &ViewCx) -> View {
    let sizes = &cx.look().size;
    let host = &settings.host;
    let pairing = if !host.enabled {
        row([text("Nothing is built here while Build server is off.")])
    } else if let Some(code) = &settings.invitation {
        row([
            text("One-time code").rigid(),
            text_field("builds.invitation", code.as_str())
                .name("One-time code")
                .read_only()
                .grow(),
            text("Valid for 10 minutes").rigid(),
        ])
    } else {
        row([
            text("Each new computer needs a one-time code.").grow(),
            button("builds.invite", "Get a code").disabled(!host.incoming),
        ])
    };
    let indent = sizes.check.size + sizes.check.gap;
    group(
        "builds.incoming",
        "Builds from other computers",
        [
            check_box(
                "builds.enable",
                "Allow other computers to build and run tests here",
                host.incoming,
            ),
            pairing
                .align(Align::Center)
                .gap(sizes.builds.gap)
                .margins(0.0, 0.0, 0.0, indent),
        ],
    )
    .gap(sizes.check.top)
}

fn general(app: &Monitor, cx: &ViewCx, busy: bool) -> View {
    let settings = &app.options;
    let mut groups = match settings.waits() {
        _ if !settings.known => vec![],
        Some(wait) => vec![getting_ready(settings, wait, cx).disabled(settings.stopping)],
        None => vec![jobs(settings, cx).disabled(busy)],
    };
    // During a wait, there is nothing yet that other computers could use.
    if settings.known
        && (settings.is_local() || settings.waits().is_none() && settings.host.incoming)
    {
        groups.push(incoming(settings, cx).disabled(busy));
    }
    if let Some(problem) = &settings.warning {
        groups.push(paragraph(problem).ink(Paint::No));
    }
    if let Some(note) = app.busy.filter(|_| settings.waits().is_none()) {
        groups.push(label("builds.wait", note));
    }
    let gap = cx.look().size.builds.gap;
    scroll("builds.server-scroll", column(groups).gap(gap)).bar_when_needed()
}

pub(crate) fn server(app: &Monitor, cx: &ViewCx) -> View {
    let settings = &app.options;
    let waits = !settings.known && !app.ready;
    let busy = app.busy.is_some() || waits || app.reader.is_none();
    let pages = settings.pages();
    // The profile can bring another choice while one of the other pages shows.
    let page = if settings.page < pages.len() {
        settings.page
    } else {
        0
    };
    let content = match page {
        1 => settings.tree(cx).disabled(busy),
        2 => settings.resources.limits(app, cx).disabled(busy),
        3 => settings.resources.permissions(app, cx).disabled(busy),
        _ => general(app, cx, busy),
    };
    let mut footer = vec![];
    if !app.main {
        footer.push(button("builds.monitor", "Build Monitor").disabled(busy));
    }
    footer.push(
        button("builds.done", "Close")
            .on_escape()
            .on_return()
            .disabled(app.busy.is_some() && settings.waits().is_none()),
    );
    sheet(
        "builds.properties",
        page,
        pages.iter().copied(),
        content,
        footer,
    )
}

pub(crate) fn wizard_view(app: &Monitor, cx: &ViewCx) -> View {
    let Some(state) = &app.options.wizard else {
        return View::new();
    };
    let busy = app.busy.is_some();
    let (banner, page, foot) = if state.second {
        (
            banner(
                "computers",
                "Remote Build Server",
                "Which computer should build your Rust projects?",
            ),
            which(app, state, cx),
            wizard_buttons(
                "builds.wizard",
                true,
                "Finish",
                app.options.can_finish(state),
            ),
        )
    } else {
        // Only the remote server needs another page.
        let next = match state.remote {
            Some(false) => "Finish",
            _ => "Next >",
        };
        (
            banner(
                "builds",
                "Local or Remote Build Server",
                "Where should your Rust projects be built?",
            ),
            place(state, cx),
            wizard_buttons("builds.wizard", false, next, state.remote.is_some()),
        )
    };
    let foot = foot.map(|button| button.when(busy, |button| button.disabled(true)));
    wizard(banner, page, foot)
}

/// The first page: another computer or this one.
fn place(state: &Wizard, cx: &ViewCx) -> View {
    let sizes = &cx.look().size;
    let gap = sizes.builds.gap;
    let answer = |id: &str, picture: &str, words: &str, more: &str, remote: bool| {
        let on = state.remote == Some(remote);
        let beside = row([icon(picture, sizes.icon_small), text(words)]);
        let choice = radio_with(id, words, beside.align(Align::Center).gap(gap), on);
        let indent = sizes.check.round + sizes.check.gap + sizes.icon_small + gap;
        column([
            choice.when(on || remote && state.remote.is_none(), View::first_focus),
            paragraph(more).margins(0.0, 0.0, 0.0, indent),
        ])
        .gap(sizes.check.top)
    };
    let answers = [
        answer(
            "builds.wizard.remote",
            "computers",
            "Remote build server",
            "Another computer with Doma does the work. This one downloads nothing for it. You need its \
             IP address and a one-time code.",
            true,
        ),
        answer(
            "builds.wizard.local",
            "builds",
            "Local build server",
            "This computer does the work and reuses compiled code. Doma downloads the compiler and its \
             tools first, which can take several minutes.",
            false,
        ),
    ];
    column([radios("builds.wizard.where", "Where to build", answers).gap(2.0 * sizes.builds.inset)])
}

/// The second page: the remote server.
fn which(app: &Monitor, state: &Wizard, cx: &ViewCx) -> View {
    let busy = app.busy.is_some();
    let paired = app.options.paired(state);
    // With an address that is only waiting for its code, that is what somebody types.
    let only_code = paired.is_none() && !state.address.is_empty();
    let mut form = vec![
        text("IP address of the build server"),
        text_field("builds.ip", state.address.as_str())
            .name("IP address")
            .when(!only_code, View::first_focus)
            .disabled(busy),
        paragraph(
            "On the same Tailscale account, enter the other computer’s Tailscale IP address.",
        ),
        text("One-time code"),
        password_field("builds.code", state.code.as_str())
            .name("One-time code")
            .when(only_code, View::first_focus)
            .disabled(busy),
        paragraph(match paired {
            Some(server) => format!(
                "Already paired with {}. No new code is needed.",
                server.name
            ),
            None => "Choose Get a code on the build server. Enter the code here within 10 minutes."
                .into(),
        })
        .id("builds.code.more"),
    ];
    if let Some(note) = app.busy {
        form.push(label("builds.wizard.wait", note));
    } else if app.options.host.incoming {
        form.push(
            label(
                "builds.wizard.ends",
                "This also turns off builds from other computers.",
            )
            .wrapped(),
        );
    }
    column(form).gap(cx.look().size.builds.gap)
}

/// Asks only if other computers lose something with it.
pub(crate) fn turn_off_view() -> View {
    alert(
        "builds.turn-off",
        "question",
        "Do you want to turn off Build server?",
        "After that, other computers can’t build and run tests here.",
        [
            button("builds.turn-off.yes", "Turn off"),
            button("builds.turn-off.no", "Cancel")
                .on_return()
                .on_escape()
                .first_focus(),
        ],
    )
}

impl Monitor {
    pub(super) fn set_up(&mut self) {
        let remote = self.options.remote.as_ref().map(|server| server.address);
        let address = remote.or(self.options.preferred_remote);
        self.options.wizard = Some(Wizard {
            address: address.map(address_text).unwrap_or_default(),
            ..Wizard::default()
        });
    }

    /// The remote server stays paired.
    pub(super) fn turn_off(&mut self, cx: &mut Cx<Message>) {
        self.options.asks_off = false;
        let host = Host {
            enabled: false,
            incoming: false,
            ..self.options.host.clone()
        };
        self.act(Action::Apply(host), cx);
    }

    pub(super) fn wizard_event(&mut self, event: Event, cx: &mut Cx<Message>) {
        let Some(wizard) = self.options.wizard.as_mut().filter(|_| self.busy.is_none()) else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("builds.wizard.remote", What::Change(Value::Bool(true))) => {
                wizard.remote = Some(true);
            }
            ("builds.wizard.local", What::Change(Value::Bool(true))) => {
                wizard.remote = Some(false);
            }
            ("builds.ip", What::Change(Value::Text(text))) => wizard.address = text,
            ("builds.code", What::Change(Value::Text(text))) => wizard.code = text,
            ("builds.wizard.back", What::Activate) => wizard.second = false,
            ("builds.wizard.next", What::Activate)
            | ("builds.ip" | "builds.code", What::Submit) => {
                self.wizard_next(cx);
            }
            ("builds.wizard.cancel", What::Activate) | ("", What::Close | What::Cancel) => {
                self.options.wizard = None;
            }
            _ => {}
        }
    }

    fn wizard_next(&mut self, cx: &mut Cx<Message>) {
        let options = &mut self.options;
        let Some(wizard) = &options.wizard else {
            return;
        };
        let host = options.host.clone();
        let next = match wizard.remote {
            Some(true) if !wizard.second => {
                options.wizard = options.wizard.take().map(|wizard| Wizard {
                    second: true,
                    ..wizard
                });
                return;
            }
            Some(true) if !options.can_finish(wizard) => return,
            Some(true) if !wizard.code.trim().is_empty() => {
                // It stays open until the other computer has answered, because an address or a code can be wrong.
                let connect = Action::Connect(wizard.address.clone(), wizard.code.clone());
                return self.act(connect, cx);
            }
            Some(true) => Host {
                enabled: true,
                mode: BuildMode::Remote,
                incoming: false,
                ..host
            },
            Some(false) => host.local(),
            None => return,
        };
        options.wizard = None;
        self.act(Action::Apply(next), cx);
    }
}
