//! The kernel's switches for Bluetooth. `doma-radio-keeper` remembers them for the next start.

use crate::follow::Task;
use doma_switches::{Event, Events, Sort, Switch, What};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

/// Tells how all of them together are now, and after that each change. `None` if there isn't one.
pub(crate) fn follow(
    place: &Path,
    mut tell: impl FnMut(Option<Switch>) + Send + 'static,
) -> io::Result<Task> {
    let events = Events::open(place)?;
    let mut switches = BTreeMap::new();
    for event in events.so_far()? {
        take(&mut switches, event);
    }
    tell(together(&switches));
    Ok(Task::spawn(async move {
        loop {
            match events.next().await {
                Ok(news) => news
                    .into_iter()
                    .for_each(|event| take(&mut switches, event)),
                Err(e) => return tracing::warn!("the switches of radios can't be followed: {e}"),
            }
            tell(together(&switches));
        }
    }))
}

fn take(switches: &mut BTreeMap<u32, Switch>, event: Event) {
    match event.what {
        _ if event.sort != Sort::Bluetooth => {}
        What::Gone => _ = switches.remove(&event.number),
        What::Added | What::Changed => _ = switches.insert(event.number, event.switch),
    }
}

/// One is enough to turn it off.
fn together(switches: &BTreeMap<u32, Switch>) -> Option<Switch> {
    switches.values().copied().reduce(|one, other| Switch {
        soft: one.soft || other.soft,
        hard: one.hard || other.hard,
    })
}
