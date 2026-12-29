//! Windows and displays, from the compositor.

use crate::model::project::Together;
use crate::model::windows::{Area, Window};
use crate::model::{News, Order, WindowUse};
use crate::program::of_process;
use doma_desktop::several::Several;
use doma_desktop::{ToCompositor, ToProgram, Topic, WindowAction};
use doma_profile::Display;
use doma_screens::protocol;

/// What the taskbar wants to hear from the compositor.
pub fn watch() -> ToCompositor {
    ToCompositor::Watch {
        what: vec![
            Topic::Windows,
            Topic::Displays,
            Topic::Super,
            Topic::Keyboard,
        ],
    }
}

/// The line for an order, if it is one for the compositor. Nothing answers it. What happens arrives as news.
pub fn line(order: &Order) -> Option<ToCompositor> {
    Some(match order {
        Order::WindowMenu {
            id,
            pinned,
            explorer,
            process,
        } => ToCompositor::WindowMenu {
            id: *id,
            pinned: *pinned,
            // One that nothing in the Start menu belongs to still has a program.
            explorer: *explorer
                || process.is_some_and(|process| of_process("/proc".as_ref(), process).is_ok()),
            properties: true,
        },
        Order::ToggleDesktop => ToCompositor::ToggleDesktop,
        Order::Project(show, seconds) => ToCompositor::Project {
            show: *show,
            seconds: *seconds,
        },
        // What comes of it is in the next line about the displays, so nobody waits for the answer.
        Order::KeepDisplays => ToCompositor::KeepDisplays { request: 0 },
        Order::DropDisplays => ToCompositor::DropDisplays { request: 0 },
        Order::Layout(layout) => ToCompositor::SetLayout { layout: *layout },
        Order::Window(id, what) => ToCompositor::Window {
            id: *id,
            action: match *what {
                WindowUse::Show => WindowAction::Activate,
                WindowUse::Minimize => WindowAction::Minimize,
            },
        },
        _ => return None,
    })
}

/// What a line of the compositor means for the taskbar.
pub fn news(line: &ToProgram) -> Option<News> {
    Some(match line {
        ToProgram::Windows { list } => News::Windows(list.iter().map(window).collect()),
        ToProgram::WindowChanged { window: changed } => News::Window(window(changed)),
        ToProgram::WindowClosed { id } => News::WindowClosed(*id),
        ToProgram::WantsEnd { id } => News::WantsEnd(*id),
        ToProgram::PinApp { id, pinned } => News::PinWindow(*id, *pinned),
        ToProgram::AppProperties {
            id,
            process,
            explorer,
        } => News::AppProperties {
            id: *id,
            process: *process,
            explorer: *explorer,
        },
        ToProgram::Keyboard { layouts, current } => News::Layouts(layouts.clone(), *current),
        ToProgram::Displays {
            list,
            screens,
            projection,
            copies,
            was,
            seconds,
            ..
        } => News::Displays(
            desktop(list),
            Together {
                several: Several::of(screens, *projection),
                parts: list.iter().map(|display| display.name.clone()).collect(),
                copies: copies.clone(),
                trial: was.and(*seconds),
            },
        ),
        _ => return None,
    })
}

fn window(window: &protocol::Window) -> Window {
    let area = window.bounds;
    Window {
        id: window.id,
        app: window.app.clone(),
        title: window.title.clone(),
        pid: window.pid,
        area: Area::new(area.x, area.y, area.width, area.height),
        active: window.active,
        minimized: window.minimized,
        maximized: window.maximized,
        parent: window.parent,
        attention: window.attention,
        silent: window.silent,
        icon: window.icon.clone(),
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
            main: false,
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
