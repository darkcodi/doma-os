//! Windows, workspaces and displays, from the compositor.

use crate::model::windows::{Area, Window};
use crate::model::{News, Order, WindowUse};
use doma_desktop::{ToCompositor, ToProgram, Topic, WindowAction};
use doma_profile::Display;
use doma_screens::protocol;

/// What the Deskbar wants to hear from the compositor.
pub fn watch() -> ToCompositor {
    ToCompositor::Watch {
        what: vec![Topic::Windows, Topic::Workspaces, Topic::Displays],
    }
}

/// The line for an order, if it is one for the compositor. Nothing answers it. What happens arrives as news.
pub fn line(order: &Order) -> Option<ToCompositor> {
    Some(match order {
        Order::Window(id, what) => ToCompositor::Window {
            id: *id,
            action: match *what {
                WindowUse::Show => WindowAction::Activate,
                WindowUse::Hide => WindowAction::Hide,
                WindowUse::Zoom => WindowAction::Zoom,
                WindowUse::Close => WindowAction::Close,
                WindowUse::Workspace(workspace) => WindowAction::ToWorkspace { workspace },
            },
        },
        Order::Workspace(workspace) => ToCompositor::ShowWorkspace {
            workspace: *workspace,
        },
        _ => return None,
    })
}

/// What a line of the compositor means for the Deskbar.
pub fn news(line: &ToProgram) -> Option<News> {
    Some(match line {
        ToProgram::Windows { list } => News::Windows(list.iter().map(window).collect()),
        ToProgram::WindowChanged { window: changed } => News::Window(window(changed)),
        ToProgram::WindowClosed { id } => News::WindowClosed(*id),
        ToProgram::Workspaces { current, count } => News::Workspaces {
            current: *current,
            count: *count,
        },
        ToProgram::Displays { list, .. } => News::Desktop(desktop(list)),
        _ => return None,
    })
}

fn window(window: &protocol::Window) -> Window {
    let area = window.bounds;
    Window {
        id: window.id,
        app: window.app.clone(),
        title: window.title.clone(),
        area: Area::new(area.x, area.y, area.width, area.height),
        tab: window.tab.x,
        active: window.active,
        minimized: window.minimized,
        workspace: window.workspace,
        stack: window.stack,
        parent: window.parent,
        attention: window.attention,
    }
}

/// All displays that are on, in logical pixels.
fn desktop(displays: &[Display]) -> Area {
    displays
        .iter()
        .filter(|display| display.on)
        .fold(Area::default(), |all, display| {
            let scale = if display.scale > 0.0 {
                display.scale
            } else {
                1.0
            };
            let (mut width, mut height) = (
                f64::from(display.width) / scale,
                f64::from(display.height) / scale,
            );
            if display.rotation % 180 == 90 {
                std::mem::swap(&mut width, &mut height);
            }
            all.with(Area::new(
                f64::from(display.x),
                f64::from(display.y),
                width,
                height,
            ))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_is_all_displays_together() {
        let display = |x, y, width, height, scale, rotation, on| Display {
            name: "one".into(),
            on,
            x,
            y,
            width,
            height,
            refresh: 60_000,
            scale,
            rotation,
        };
        let all = desktop(&[
            display(0, 0, 3840, 2160, 2.0, 0, true),
            display(1920, 0, 1200, 1920, 1.0, 90, true),
            display(9999, 0, 100, 100, 1.0, 0, false),
        ]);
        assert_eq!(all, Area::new(0.0, 0.0, 3840.0, 1200.0));
        assert_eq!(desktop(&[]), Area::default());
    }
}
