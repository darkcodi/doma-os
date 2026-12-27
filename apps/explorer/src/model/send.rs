//! **Send to**: files on their way to another device of the private network.

use super::*;
use crate::disk::read::Entry;
use crate::words;

/// Reasons that a message has room for.
const MOST: usize = 5;

impl Explorer {
    /// The devices that take files, in a menu of their own. `None` if this computer isn't connected to any network.
    pub(super) fn send_item(&self, chosen: &[&Entry]) -> Option<Item> {
        let devices = self.devices.as_ref()?;
        let sorry = |id: &str, text: &str| {
            let item = Item::new(format!("explorer.send-to.{id}"), text, "").only_if(false);
            vec![item]
        };
        let inside = if chosen.iter().any(|entry| entry.folder) {
            sorry("no-folders", "Folders can't be sent, only files")
        } else if devices.is_empty() {
            sorry("nobody", "None of your other devices is online")
        } else {
            let items = devices.iter().map(|device| {
                let id = format!("explorer.send-to.{}", device.id);
                Item::new(id, device.name.as_str(), "").with_icon(device.icon)
            });
            items.collect()
        };
        Some(Item {
            inside,
            ..Item::new("explorer.send-to", "Send to", "")
        })
    }

    /// Sends what is selected to this device.
    pub(super) fn send_chosen(&mut self, key: &str, device: &str) {
        let mut devices = self.devices.iter().flatten();
        let (Some(device), files) = (devices.find(|one| one.id == device), self.chosen(key)) else {
            return;
        };
        if files.is_empty() {
            return;
        }
        let device = device.clone();
        let work = self.turn();
        let job = Work {
            kind: WorkKind::Send,
            names: files.iter().map(|file| name_of(file)).collect(),
            device: device.clone(),
            parent: Some(key.into()),
            ..Work::default()
        };
        self.works.insert(work, job);
        self.ask(Ask::Send {
            work,
            device: device.id,
            files,
        });
        self.wait_for(work);
    }

    pub(super) fn has_sent(&mut self, id: u64, done: Sent) {
        let Some(work) = self.works.remove(&id) else {
            return;
        };
        self.windows
            .retain(|window| !matches!(window.what, Show::Progress(work) if work == id));
        // Whoever has stopped it knows that.
        if done.stopped || done.left.is_empty() {
            return;
        }
        let names: Vec<String> = done.left.iter().map(|(file, _)| name_of(file)).collect();
        let were = if names.len() == 1 {
            "wasn't"
        } else {
            "weren't"
        };
        let text = format!(
            "{} {were} sent to {}.",
            words::names(&names),
            work.device.name
        );
        // A device that is gone is the same reason for all of them.
        let mut reasons: Vec<String> = Vec::new();
        for (_, why) in done.left {
            if !reasons.contains(&why) {
                reasons.push(why);
            }
        }
        reasons.truncate(MOST);
        let alert = Alert::note(work.title(), text, reasons.join("\n"));
        self.alert(work.parent.as_deref(), alert);
    }

    /// Explorer ended meanwhile.
    pub(super) fn sending_was_cut_off(&mut self, names: &[String], device: &str) {
        let text = match names {
            [one] => format!("{one} wasn't sent to {device}."),
            _ => format!("Not everything was sent to {device}."),
        };
        let title = format!("Send {} to {device}", words::those(names));
        let more = "Explorer ended before that was done. Send what is missing once more.";
        self.alert(None, Alert::note(title, text, more.into()));
    }
}
