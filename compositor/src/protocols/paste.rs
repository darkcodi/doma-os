//! What an app in a room gets of the clipboard.
//!
//! Every other app is told of the clipboard by Smithay as soon as it has the keyboard, and may read it. An app in a room is told the
//! same, but by this file, and its reading goes through here:
//!
//! | What it reads | What happens |
//! | --- | --- |
//! | What it has copied itself | It gets it |
//! | Anything, right after a key for pasting in one of its windows | It gets it |
//! | The selection, right after a click with the middle button there | It gets it |
//! | Anything, after another click or key there | Its room decides, which may ask the owner. Meanwhile it waits |
//! | Anything else | It gets it if its room has a yes already, else nothing |
//!
//! Its room is a program that has said so with [`doma_desktop::ToCompositor::GuardClipboard`]. The compositor never waits for it.

use std::{
    collections::HashMap,
    os::fd::OwnedFd,
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    reexports::{
        wayland_protocols::wp::primary_selection::zv1::server::{
            zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1 as PrimaryDevice,
            zwp_primary_selection_offer_v1::{self, ZwpPrimarySelectionOfferV1 as PrimaryOffer},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, Resource,
            protocol::{
                wl_data_device::WlDataDevice,
                wl_data_offer::{self, WlDataOffer},
                wl_surface::WlSurface,
            },
        },
    },
    wayland::{
        Dispatch2,
        selection::{
            SelectionHandler, SelectionTarget,
            data_device::{
                current_data_device_selection_userdata, request_data_device_client_selection,
            },
            primary_selection::{
                current_primary_selection_userdata, request_primary_client_selection,
            },
        },
    },
};

use crate::{clients, state::State};

/// So long a key for pasting opens the clipboard. An app asks what kinds there are and then reads one or two of them.
const OPEN: Duration = Duration::from_secs(2);
/// So long after a click or a key, a read is something that a person has wanted: **Edit › Paste** in the app's own menu.
const BY_HAND: Duration = Duration::from_millis(1500);
/// More reads of one app don't wait for an answer.
const MOST_WAITING: usize = 32;

/// What was copied or selected last.
#[derive(Debug, Clone, Default)]
struct Copied {
    /// Each time somebody copies, it is another one.
    number: u64,
    /// Empty if there is nothing.
    types: Vec<String>,
    /// The app in a room that has copied it. `None`: another one.
    by: Option<Arc<str>>,
}

#[derive(Debug, Clone, Copy)]
struct Open {
    until: Instant,
    clipboard: bool,
    /// What the middle button pastes.
    selection: bool,
}

/// A read that waits for an answer.
#[derive(Debug)]
struct Waiting {
    kind: SelectionTarget,
    number: u64,
    form: String,
    to: OwnedFd,
}

/// What is known about one app in a room.
#[derive(Debug, Default)]
struct App {
    open: Option<Open>,
    /// Somebody has last clicked or typed there.
    touched: Option<Instant>,
    /// After a yes, it may read this one again without a question.
    allowed: [u64; 2],
    waiting: Vec<Waiting>,
    /// Its room was asked and hasn't answered.
    asked: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Paste {
    copied: [Copied; 2],
    last: u64,
    /// The app in a room that has the keyboard, and what it was told on which of its devices.
    reader: Option<Client>,
    told: Vec<(Device, u64)>,
    apps: HashMap<Arc<str>, App>,
}

#[derive(Debug, Clone, PartialEq)]
enum Device {
    Clipboard(WlDataDevice),
    Selection(PrimaryDevice),
}

impl Device {
    fn kind(&self) -> SelectionTarget {
        match self {
            Device::Clipboard(_) => SelectionTarget::Clipboard,
            Device::Selection(_) => SelectionTarget::Primary,
        }
    }
}

fn at(kind: SelectionTarget) -> usize {
    match kind {
        SelectionTarget::Clipboard => 0,
        SelectionTarget::Primary => 1,
    }
}

/// Belongs to an offer that an app in a room has got.
#[derive(Debug)]
struct Offered {
    kind: SelectionTarget,
    number: u64,
}

impl Dispatch2<WlDataOffer, State> for Offered {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &WlDataOffer,
        request: wl_data_offer::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        if let wl_data_offer::Request::Receive { mime_type, fd } = request {
            state.reads_what_was_copied(client, self, mime_type, fd);
        }
    }
}

impl Dispatch2<PrimaryOffer, State> for Offered {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &PrimaryOffer,
        request: zwp_primary_selection_offer_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        if let zwp_primary_selection_offer_v1::Request::Receive { mime_type, fd } = request {
            state.reads_what_was_copied(client, self, mime_type, fd);
        }
    }
}

/// Who gets what.
impl State {
    /// Somebody has copied something of these kinds, or nothing is there any more.
    pub(crate) fn note_copied(
        &mut self,
        kind: SelectionTarget,
        types: Vec<String>,
        by: Option<Client>,
    ) {
        let paste = &mut self.protocols.paste;
        paste.last += 1;
        paste.copied[at(kind)] = Copied {
            number: paste.last,
            types,
            by: by.as_ref().and_then(clients::room),
        };
        // What waits for the one before never gets it.
        for app in paste.apps.values_mut() {
            app.waiting.retain(|waiting| waiting.kind != kind);
        }
    }

    /// Another program has the keyboard. Returns the one that Smithay may tell of the clipboard.
    pub(super) fn reader_changed(&mut self, client: Option<Client>) -> Option<Client> {
        let (room, other) = match client {
            Some(client) if clients::is_sandboxed(&client) => (Some(client), None),
            other => (None, other),
        };
        let paste = &mut self.protocols.paste;
        if paste.reader != room {
            paste.reader = room;
            paste.told.clear();
        }
        other
    }

    /// Tells the app in a room that has the keyboard what is on the clipboard, if it doesn't know yet. At the end of each turn,
    /// because the app may also just have made the object that it is told on.
    pub(crate) fn tell_reader(&mut self) {
        let Some(client) = self.protocols.paste.reader.clone() else {
            return;
        };
        let backend = self.display_handle.backend_handle();
        let mut objects = Vec::new();
        let names = [
            WlDataDevice::interface().name,
            PrimaryDevice::interface().name,
        ];
        let seen = backend.with_all_objects_for(client.id(), |id| {
            if names.contains(&id.interface().name) {
                objects.push(id);
            }
        });
        if seen.is_err() {
            self.protocols.paste.reader = None;
            self.protocols.paste.told.clear();
            return;
        }
        let devices: Vec<Device> = objects
            .into_iter()
            .filter_map(|id| {
                let interface = id.interface().name;
                if interface == WlDataDevice::interface().name {
                    let device = WlDataDevice::from_id(&self.display_handle, id).ok()?;
                    Some(Device::Clipboard(device))
                } else if interface == PrimaryDevice::interface().name {
                    let device = PrimaryDevice::from_id(&self.display_handle, id).ok()?;
                    Some(Device::Selection(device))
                } else {
                    None
                }
            })
            .collect();
        let paste = &mut self.protocols.paste;
        paste.told.retain(|(device, _)| devices.contains(device));
        for device in devices {
            let kind = device.kind();
            let copied = &paste.copied[at(kind)];
            let known = paste.told.iter_mut().find(|(known, _)| *known == device);
            match known {
                Some((_, number)) if *number == copied.number => continue,
                Some((_, number)) => *number = copied.number,
                None => paste.told.push((device.clone(), copied.number)),
            }
            offer(&self.display_handle, &client, &device, copied);
        }
    }

    fn reads_what_was_copied(
        &mut self,
        client: &Client,
        offered: &Offered,
        form: String,
        to: OwnedFd,
    ) {
        let Offered { kind, number } = *offered;
        let paste = &mut self.protocols.paste;
        let copied = &paste.copied[at(kind)];
        if copied.number != number || !copied.types.contains(&form) {
            return;
        }
        // Without a name it is in the sandbox of somebody else, and nobody can answer for it.
        let name = clients::room(client).unwrap_or_else(|| "".into());
        let own = copied.by.as_ref().is_some_and(|by| *by == name);
        let now = Instant::now();
        let covered = self.is_covered();
        let paste = &mut self.protocols.paste;
        let app = paste.apps.entry(name.clone()).or_default();
        let open = app.open.is_some_and(|open| {
            let this = match kind {
                SelectionTarget::Clipboard => open.clipboard,
                SelectionTarget::Primary => open.selection,
            };
            this && now < open.until
        });
        if !covered && (own || open || app.allowed[at(kind)] == number) {
            return self.hand_over(kind, form, to);
        }
        let by_hand = app
            .touched
            .is_some_and(|touched| now.duration_since(touched) < BY_HAND);
        if covered || name.is_empty() || app.waiting.len() >= MOST_WAITING {
            return;
        }
        app.waiting.push(Waiting {
            kind,
            number,
            form,
            to,
        });
        if !std::mem::replace(&mut app.asked, true)
            && !self.desktop.ask_for_clipboard(&name, by_hand)
        {
            self.clipboard_answered(&name, false);
        }
    }

    /// The room of this app has decided, or nobody can.
    pub(crate) fn clipboard_answered(&mut self, app: &str, yes: bool) {
        let paste = &mut self.protocols.paste;
        let Some(app) = paste.apps.get_mut(app) else {
            return;
        };
        app.asked = false;
        let waiting = std::mem::take(&mut app.waiting);
        if !yes {
            // Closing the pipes says that there is nothing.
            return;
        }
        // The app may have given up by now. If somebody tries again, there is no other question.
        app.allowed = [0, 1].map(|at| paste.copied[at].number);
        for Waiting {
            kind,
            number,
            form,
            to,
        } in waiting
        {
            if self.protocols.paste.copied[at(kind)].number == number {
                self.hand_over(kind, form, to);
            }
        }
    }

    /// Whoever has copied it writes it to `to`.
    fn hand_over(&mut self, kind: SelectionTarget, form: String, to: OwnedFd) {
        let seat = self.seat.handle().clone();
        let provider = match kind {
            SelectionTarget::Clipboard => current_data_device_selection_userdata::<State>(&seat),
            SelectionTarget::Primary => current_primary_selection_userdata::<State>(&seat),
        };
        let provider = provider.map(|provider| provider.clone());
        if let Some(provider) = provider {
            return self.send_selection(kind, form, to, seat, &provider);
        }
        let sent = match kind {
            SelectionTarget::Clipboard => {
                request_data_device_client_selection::<State>(&seat, form, to)
                    .map_err(|error| error.to_string())
            }
            SelectionTarget::Primary => request_primary_client_selection::<State>(&seat, form, to)
                .map_err(|error| error.to_string()),
        };
        if let Err(error) = sent {
            tracing::debug!("There is nothing to paste any more: {error}");
        }
    }
}

/// What a person does in the windows of such an app.
impl State {
    fn touched_app(&mut self, surface: Option<WlSurface>) -> Option<&mut App> {
        let client = surface?.client()?;
        let name =
            clients::room(&client).or_else(|| clients::is_sandboxed(&client).then(|| "".into()))?;
        let paste = &mut self.protocols.paste;
        let now = Instant::now();
        // Whoever has left is forgotten here.
        paste.apps.retain(|other, app| {
            let recent = |touched| now.duration_since(touched) < Duration::from_secs(600);
            *other == name || app.asked || app.touched.is_some_and(recent)
        });
        let app = paste.apps.entry(name).or_default();
        app.touched = Some(now);
        Some(app)
    }

    /// The window with the keyboard has got a key. `pastes`: one that means pasting.
    pub(crate) fn typed_in_app(&mut self, pastes: bool) {
        let surface = self.seat.keyboard().current_focus();
        if let Some(app) = self.touched_app(surface)
            && pastes
        {
            app.open = Some(Open {
                until: Instant::now() + OPEN,
                clipboard: true,
                // `Shift+Insert` in a terminal.
                selection: true,
            });
        }
    }

    /// A button, a finger or a pen went down or up on this surface. `middle`: the button that pastes.
    pub(crate) fn clicked_in_app(&mut self, surface: Option<WlSurface>, middle: bool) {
        if let Some(app) = self.touched_app(surface)
            && middle
        {
            let clipboard = app
                .open
                .is_some_and(|open| open.clipboard && Instant::now() < open.until);
            app.open = Some(Open {
                until: Instant::now() + OPEN,
                clipboard,
                selection: true,
            });
        }
    }
}

fn offer(display: &DisplayHandle, client: &Client, device: &Device, copied: &Copied) {
    let data = Offered {
        kind: device.kind(),
        number: copied.number,
    };
    let is_empty = copied.types.is_empty();
    match device {
        Device::Clipboard(device) => {
            if is_empty {
                return device.selection(None);
            }
            let made =
                client.create_resource::<WlDataOffer, _, State>(display, device.version(), data);
            let Ok(offer) = made else { return };
            device.data_offer(&offer);
            for form in &copied.types {
                offer.offer(form.clone());
            }
            device.selection(Some(&offer));
        }
        Device::Selection(device) => {
            if is_empty {
                return device.selection(None);
            }
            let made =
                client.create_resource::<PrimaryOffer, _, State>(display, device.version(), data);
            let Ok(offer) = made else { return };
            device.data_offer(&offer);
            for form in &copied.types {
                offer.offer(form.clone());
            }
            device.selection(Some(&offer));
        }
    }
}
