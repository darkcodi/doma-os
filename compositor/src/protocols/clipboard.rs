//! 1Password's clipboard library opens a separate Wayland connection for each operation.
//! It needs data control, but must never get a clipboard manager's view of other apps.
//! The only offer it can get back is a pipe to its own current source, to compare before clearing.

use super::selection::Provider;
use crate::{clients, state::State};
use smithay::{
    reexports::{
        wayland_protocols::ext::data_control::v1::server::{
            ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
            ext_data_control_manager_v1::{self as manager, ExtDataControlManagerV1 as Manager},
            ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
            ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::{ClientId, GlobalId},
        },
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        selection::{
            SelectionTarget,
            data_device::{clear_data_device_selection, set_data_device_selection},
        },
    },
};
use std::{
    collections::HashMap,
    fs,
    os::{fd::AsFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    sync::Mutex,
};

// The session manager keeps old proxies alive for windows opened before an update.
// The peer is already a sibling (clients::runs_proxy). Require its exact executable
// in a system installed by root, never just a matching filename in the store.
fn installed_proxy(program: &Path, run: &Path, profiles: &Path) -> bool {
    let matches = |system: PathBuf| {
        fs::canonicalize(system.join("sw/bin/doma-app-proxy"))
            .ok()
            .as_deref()
            == Some(program)
    };
    if matches(run.join("current-system")) || matches(run.join("booted-system")) {
        return true;
    }
    // A window can also have opened between two updates since boot.
    let Ok(generations) = fs::read_dir(profiles) else {
        return false;
    };
    generations.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix("system-"))
            .and_then(|name| name.strip_suffix("-link"))
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
            && matches(entry.path())
    })
}

// Only the system package uses this compatibility path. The launcher is a wrapper.
fn packaged() -> Option<PathBuf> {
    let launcher = fs::canonicalize("/run/current-system/sw/bin/1password").ok()?;
    Some(
        launcher
            .parent()?
            .parent()?
            .join("share/1password/1password"),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Process {
    pid: i32,
    // A reused PID must not inherit an earlier connection.
    inode: u64,
}

impl Process {
    fn of(client: &Client, expected: &std::path::Path) -> Option<Self> {
        let pid = clients::pid(client)?;
        let inode = fs::metadata(format!("/proc/{pid}")).ok()?.ino();
        // exec keeps both the PID and the directory inode. Check the executable on each request.
        if fs::read_link(format!("/proc/{pid}/exe")).ok()? != expected {
            return None;
        }
        Some(Self { pid, inode })
    }
}

#[derive(Debug)]
pub(crate) struct Helpers {
    system_root: PathBuf,
    program: Option<PathBuf>,
    clients: HashMap<ClientId, (Process, GlobalId)>,
    copy: Option<Current>,
}

#[derive(Debug)]
struct Current {
    owner: Process,
    source: Source,
    types: Vec<String>,
    checked: bool,
}

impl Helpers {
    pub(super) fn new() -> Self {
        Self {
            system_root: "/".into(),
            program: packaged(),
            clients: HashMap::new(),
            copy: None,
        }
    }

    pub(crate) fn remove_departed(&mut self, display: &DisplayHandle) {
        let backend = display.backend_handle();
        self.clients.retain(|id, (_, global)| {
            if backend.get_client_data(id.clone()).is_ok() {
                return true;
            }
            display.remove_global::<State>(global.clone());
            false
        });
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(copy) = self.copy.take() {
            copy.source.cancelled();
        }
    }

    pub(crate) fn current(&self, source: &Source) -> bool {
        self.copy
            .as_ref()
            .is_some_and(|copy| copy.source == *source)
    }

    fn process(&self, client: &Client) -> Option<Process> {
        let (known, _) = self.clients.get(&client.id())?;
        Process::of(client, self.program.as_deref()?).filter(|now| now == known)
    }

    fn own(&self, client: &Client) -> Option<&Current> {
        self.copy
            .as_ref()
            .filter(|copy| Some(copy.owner) == self.process(client))
    }
}

impl State {
    /// For a proxied app this runs after the proxy gives us the peer credentials, before its first sync.
    pub(crate) fn recognize_clipboard_helper(&mut self, client: &Client) {
        let Some(expected) = &self.protocols.helpers.program else {
            return;
        };
        let Some(process) = Process::of(client, expected) else {
            return;
        };
        // A sibling with the right name alone cannot vouch for a clipboard helper.
        if clients::is_proxy(client) {
            let Ok(peer) = client.get_credentials(&self.display_handle) else {
                return;
            };
            let Ok(proxy) = fs::read_link(format!("/proc/{}/exe", peer.pid)) else {
                return;
            };
            let root = &self.protocols.helpers.system_root;
            if !installed_proxy(
                &proxy,
                &root.join("run"),
                &root.join("nix/var/nix/profiles"),
            ) {
                return;
            }
        }
        let global = self
            .display_handle
            .create_global::<State, Manager, _>(1, Only(client.id()));
        self.protocols
            .helpers
            .clients
            .insert(client.id(), (process, global));
    }

    fn remove_copy(&mut self, source: &Source) {
        if self.protocols.helpers.current(source) {
            self.protocols.helpers.cancel();
            clear_data_device_selection(&self.display_handle, self.seat.handle());
            self.note_copied(SelectionTarget::Clipboard, Vec::new(), None);
        }
    }
}

struct Only(ClientId);
struct Control;
struct Check(Option<Source>);
struct Echo(Source);

struct Types(Mutex<Option<Vec<String>>>);

impl GlobalDispatch2<Manager, State> for Only {
    fn can_view(&self, client: &Client) -> bool {
        client.id() == self.0
    }

    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        new: New<Manager>,
        data: &mut DataInit<'_, State>,
    ) {
        data.init(new, Control);
    }
}

impl Dispatch2<Manager, State> for Control {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &Manager,
        request: manager::Request,
        display: &DisplayHandle,
        data: &mut DataInit<'_, State>,
    ) {
        match request {
            manager::Request::CreateDataSource { id } => {
                data.init(id, Types(Mutex::new(Some(Vec::new()))));
            }
            manager::Request::GetDataDevice { id, .. } => {
                let own = state.protocols.helpers.own(client);
                // A fresh clear request must follow a read of the very same source. An old
                // device can't clear a replacement even if it serves exactly the same text.
                let check = own
                    .filter(|copy| copy.checked)
                    .map(|copy| copy.source.clone());
                let device = data.init(id, Check(check));
                if let Some(copy) = own
                    && let Ok(offer) = client.create_resource::<Offer, _, State>(
                        display,
                        1,
                        Echo(copy.source.clone()),
                    )
                {
                    device.data_offer(&offer);
                    for form in &copy.types {
                        offer.offer(form.clone());
                    }
                    device.selection(Some(&offer));
                } else {
                    device.selection(None);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch2<Source, State> for Types {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &Source,
        request: source::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        if let source::Request::Offer { mime_type } = request
            && let Ok(mut types) = self.0.lock()
            && let Some(types) = types.as_mut()
            && types.len() < 64
            && mime_type.len() <= 1024
        {
            types.push(mime_type);
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, source: &Source) {
        state.remove_copy(source);
    }
}

impl Dispatch2<Device, State> for Check {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &Device,
        request: device::Request,
        display: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        let device::Request::SetSelection { source } = request else {
            return;
        };
        let Some(source) = source else {
            if let Some(checked) = &self.0
                && state
                    .protocols
                    .helpers
                    .own(client)
                    .is_some_and(|copy| &copy.source == checked)
            {
                state.remove_copy(checked);
            }
            return;
        };
        let Some(types) = source
            .data::<Types>()
            .and_then(|types| types.0.lock().ok()?.take())
        else {
            return;
        };
        let helpers = &state.protocols.helpers;
        let focused = state
            .seat
            .keyboard()
            .current_focus()
            .and_then(|surface| surface.client());
        let Some(owner) = helpers.process(client) else {
            source.cancelled();
            return;
        };
        if state.is_covered()
            || types.is_empty()
            || Some(owner) != focused.as_ref().and_then(|client| helpers.process(client))
        {
            source.cancelled();
            return;
        }
        state.thirdparty.proxy.somebody_copied();
        state.protocols.helpers.cancel();
        state.protocols.helpers.copy = Some(Current {
            owner,
            source: source.clone(),
            types: types.clone(),
            checked: false,
        });
        state.note_copied(SelectionTarget::Clipboard, types.clone(), source.client());
        set_data_device_selection(
            display,
            state.seat.handle(),
            types,
            Provider::Helper(source),
        );
    }
}

impl Dispatch2<Offer, State> for Echo {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &Offer,
        request: offer::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        let helpers = &mut state.protocols.helpers;
        if let offer::Request::Receive { mime_type, fd } = request
            && let Some(owner) = helpers.process(client)
            && let Some(copy) = &mut helpers.copy
            && copy.owner == owner
            && copy.source == self.0
            && copy.types.contains(&mime_type)
        {
            copy.checked = true;
            copy.source.send(mime_type, fd.as_fd());
        }
    }
}

#[cfg(test)]
mod tests;
