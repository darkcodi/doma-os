//! The conversation with Doma's compositor: trees for tests, saving, and lines for parts of the desktop.

use std::collections::HashSet;

use calloop::{Interest, LoopHandle, Mode, PostAction, RegistrationToken, generic::Generic};
use doma_desktop::{
    Client, ClientEvent, Commands, Counts, Refusal, Repaint, ToCompositor, ToProgram, Topic,
    WindowAction, code,
};
use doma_screens::protocol::Node;

use super::{Shell, surfaces::Role};
use crate::{
    app::Kind,
    host::{Mark, WinId},
};

pub(super) struct Desktop {
    pub client: Client,
    /// Questions that are answered once everything before them is handled and shown.
    waiting: Vec<Waiting>,
}

struct Waiting {
    request: u64,
    /// Also wait for slow work.
    idle: bool,
    round: Round,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Round {
    /// Input that was sent before may still be on its way.
    Input,
    /// All input is here. Now everything has to be handled and drawn.
    Handling,
    /// The pictures are on their way to the compositor.
    Shown,
}

/// Comes back from the compositor once it has read everything sent before.
#[derive(Debug, Clone, Copy)]
pub(super) struct SyncRound {
    request: u64,
}

impl Desktop {
    /// With what listens to it.
    pub fn new(
        client: Client,
        events: &LoopHandle<'static, Shell>,
    ) -> Result<(Desktop, RegistrationToken), String> {
        use std::os::fd::AsFd;
        let fd = client
            .as_fd()
            .try_clone_to_owned()
            .map_err(|error| error.to_string())?;
        let link = events
            .insert_source(
                Generic::new(fd, Interest::READ, Mode::Level),
                |_, _, shell: &mut Shell| {
                    shell.read_desktop();
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| error.to_string())?;
        let mut client = client;
        client.send(&ToCompositor::Watch {
            what: vec![Topic::Clicks],
        });
        let desktop = Desktop {
            client,
            waiting: Vec::new(),
        };
        Ok((desktop, link))
    }
}

impl Shell {
    fn read_desktop(&mut self) {
        let events = match &mut self.desktop {
            Some(desktop) => desktop.client.dispatch(),
            None => return,
        };
        for event in events {
            match event {
                ClientEvent::Line(line) => self.hear(line),
                ClientEvent::Gone => {
                    // The session manager starts the app again once there is another compositor.
                    let _ = self.save_now();
                    if self.host.outlives_desktop() {
                        self.is_gone = true;
                    } else {
                        self.exit.get_or_insert(0);
                    }
                }
            }
        }
    }

    fn hear(&mut self, line: ToProgram) {
        self.by_person |= line == ToProgram::Super;
        match line {
            ToProgram::Welcome { .. } => {}
            ToProgram::Clicks(clicks) => self.host.clicks = clicks,
            ToProgram::Describe { on } => {
                self.host.describing = on;
                for win in &mut self.host.wins {
                    win.tree_changed = true;
                }
            }
            ToProgram::Sync { request } => self.wait_for(request, false),
            ToProgram::Idle { request } => self.wait_for(request, true),
            ToProgram::Invoke {
                request,
                window,
                id,
                action,
                value,
            } => {
                let done = self.host.invoke(&window, &id, &action, value.as_deref());
                let done = done.map_err(|refusal| Refusal::new(refusal.code, refusal.message));
                self.answer(request, done);
            }
            ToProgram::Repaint { request, window } => {
                let result = self
                    .host
                    .by_key(&window)
                    .map(|win| win.id)
                    .and_then(|id| self.repaint(id));
                let answer = match result {
                    Some((pixels, most)) => Ok(Repaint {
                        differing_pixels: pixels as u64,
                        largest_difference: most,
                    }),
                    None => Err(Refusal::new(
                        code::NOT_FOUND,
                        format!("No window \"{window}\" is shown."),
                    )),
                };
                self.answer(request, answer);
            }
            ToProgram::Counts { request } => {
                let counts = self.host.counts;
                self.answer(
                    request,
                    Ok(Counts {
                        // Being asked is not a reason to count.
                        wakeups: counts.wakeups,
                        views: counts.views,
                        layouts: counts.layouts,
                        frames: counts.frames,
                        damaged_pixels: counts.damaged_pixels,
                    }),
                );
            }
            ToProgram::Save { request } => {
                let saved = self.save_now().map_err(|error| {
                    Refusal::new(code::FAILED, format!("The state can't be written: {error}"))
                });
                self.answer(request, saved);
            }
            ToProgram::ReloadLook { request } => {
                let done = self
                    .host
                    .reload_look()
                    .map_err(|problem| Refusal::new(code::FAILED, problem));
                self.answer(request, done);
            }
            ToProgram::Commands { request, window } => {
                let list = self.host.commands(&window);
                self.answer(request, Ok(Commands { list }));
            }
            line => match line.request() {
                Some(request) => {
                    let name = self.host.info.name;
                    let refusal =
                        Refusal::new(code::UNSUPPORTED, format!("{name} doesn't know this line."));
                    self.answer(request, Err::<(), _>(refusal));
                }
                None => self.host.hear(&line),
            },
        }
    }

    /// Raises, minimizes, maximizes or closes a window of this app.
    pub(super) fn act_on(&mut self, id: WinId, action: WindowAction) {
        let Some(win) = self.host.win(id) else { return };
        if let Some(desktop) = &mut self.desktop {
            desktop.client.send(&ToCompositor::OwnWindow {
                window: win.spec.key.clone(),
                action,
            });
            return;
        }
        // On another desktop, for development. It doesn't know our lines.
        let Some(at) = self.shown(id) else { return };
        let Role::Window(window) = &self.shown[at].role else {
            return;
        };
        match action {
            WindowAction::Maximize => window.set_maximized(),
            WindowAction::Restore => window.unset_maximized(),
            WindowAction::Minimize => window.set_minimized(),
            _ => tracing::debug!("only Doma's desktop does this to a window: {action:?}"),
        }
    }

    /// The person holds the title of a window that draws its own frame.
    pub(super) fn move_window(&mut self, id: WinId) {
        let window = self.shown(id).map(|at| &self.shown[at].role);
        if let (Some(Role::Window(window)), Some(seat), Some(serial)) =
            (window, &self.seat, self.serial)
        {
            window.move_(&seat.seat, serial);
        }
    }

    fn answer(&mut self, request: u64, answer: Result<impl serde::Serialize, Refusal>) {
        if let Some(desktop) = &mut self.desktop {
            desktop.client.answer(request, answer);
        }
    }

    fn wait_for(&mut self, request: u64, idle: bool) {
        // Input travels on the Wayland socket. What was sent there before is here once this comes back.
        self.conn.display().sync(&self.qh, SyncRound { request });
        if let Some(desktop) = &mut self.desktop {
            desktop.waiting.push(Waiting {
                request,
                idle,
                round: Round::Input,
            });
        }
    }

    pub(super) fn round_done(&mut self, round: SyncRound) {
        let Some(desktop) = &mut self.desktop else {
            return;
        };
        let Some(at) = desktop
            .waiting
            .iter()
            .position(|waiting| waiting.request == round.request)
        else {
            return;
        };
        match desktop.waiting[at].round {
            Round::Input => desktop.waiting[at].round = Round::Handling,
            Round::Handling => {}
            Round::Shown => {
                desktop.waiting.remove(at);
                desktop.client.answer(round.request, Ok(()));
            }
        }
    }

    /// Sends trees that are different, and goes on with questions that waited for them.
    pub(super) fn answer_desktop(&mut self) {
        if self.desktop.is_none() {
            return;
        }
        if self.host.describing {
            let changed: Vec<WinId> = self
                .host
                .wins
                .iter_mut()
                .filter_map(|win| {
                    let changed = win.opened && std::mem::take(&mut win.tree_changed);
                    changed.then_some(win.id)
                })
                .collect();
            let mut sent = HashSet::new();
            for id in changed {
                let id = self.host.top_of(id);
                let Some(win) = self.host.win(id).filter(|_| sent.insert(id)) else {
                    continue;
                };
                let window = win.spec.key.clone();
                // The compositor knows where the content of a window begins. For a bar, it only knows the surface, and that
                // begins with the room for the shadow.
                let [above, _, _, beside] = match win.spec.kind {
                    Kind::Bar(_) => win.around,
                    _ => [0; 4],
                };
                if let (Some(mut root), Some(desktop)) = (self.host.tree(id), &mut self.desktop) {
                    move_by(&mut root.children, beside.into(), above.into());
                    desktop.client.send(&ToCompositor::Tree { window, root });
                }
            }
        }
        let settled = self.is_settled();
        let resting = settled && self.host.running() == 0;
        let Some(desktop) = &mut self.desktop else {
            return;
        };
        for waiting in &mut desktop.waiting {
            if waiting.round == Round::Handling && if waiting.idle { resting } else { settled } {
                waiting.round = Round::Shown;
                let request = waiting.request;
                self.conn.display().sync(&self.qh, SyncRound { request });
            }
        }
    }

    /// Whether everything that is known has been handled and shown, as far as somebody can see it. A menu that was just
    /// opened isn't there before the compositor has said how large it may be.
    fn is_settled(&self) -> bool {
        self.host.is_settled_but(|win| {
            self.shown(win.id).is_none_or(|at| {
                let shown = &self.shown[at];
                let is_shown = win.mark == Mark::Nothing && win.damage.is_empty();
                shown.hidden || shown.configured && is_shown
            })
        })
    }
}

fn move_by(nodes: &mut [Node], x: f64, y: f64) {
    for node in nodes {
        node.bounds.x += x;
        node.bounds.y += y;
        move_by(&mut node.children, x, y);
    }
}
