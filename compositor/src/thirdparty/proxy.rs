//! `doma_app_proxy_v1`: what the app proxy knows about an app and this compositor can't see for itself. That is who it is,
//! which of its windows is which after the desktop was replaced, and that it owned the clipboard.
//!
//! Only the app proxy sees this protocol, because it lets a program speak for another one.

use std::os::fd::{AsFd, OwnedFd};

use smithay::{
    input::dnd::Source,
    reexports::wayland_server::{
        Client, DataInit, DisplayHandle, New, Resource, protocol::wl_data_source::WlDataSource,
    },
    wayland::{
        Dispatch2, GlobalDispatch2,
        selection::{
            SelectionTarget,
            data_device::{clear_data_device_selection, set_data_device_selection},
        },
    },
};

use crate::{clients, protocols::selection::Provider, state::State};
use wire::doma_app_proxy_v1::{DomaAppProxyV1, Request};

/// Made from the description that the proxy keeps.
#[allow(
    missing_docs,
    missing_debug_implementations,
    non_upper_case_globals,
    non_camel_case_types,
    unused,
    clippy::all
)]
mod wire {
    use smithay::reexports::{wayland_protocols, wayland_server};

    use wayland_protocols::xdg::shell::server::*;
    use wayland_server::protocol::*;

    pub mod __interfaces {
        use smithay::reexports::{wayland_protocols, wayland_server};

        use wayland_protocols::xdg::shell::server::__interfaces::*;
        use wayland_server::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!(
            "../services/app-proxy/protocol/doma-app-proxy-v1.xml"
        );
    }
    use self::__interfaces::*;

    wayland_scanner::generate_server_code!("../services/app-proxy/protocol/doma-app-proxy-v1.xml");
}

/// Something that was copied on the compositor before this one. Its app still has the data.
#[derive(Debug, Clone)]
pub struct Restored(WlDataSource);

impl Restored {
    pub(crate) fn send(&self, mime_type: String, to: OwnedFd) {
        self.0.send(mime_type, to.as_fd());
    }
}

#[derive(Debug, Default)]
pub(crate) struct Proxied {
    /// Something was copied on this compositor, so what an app had copied before no longer counts.
    copied: bool,
    restored: Option<WlDataSource>,
}

impl Proxied {
    pub(crate) fn somebody_copied(&mut self) {
        self.copied = true;
        // Smithay only knows how to tell an app that copied here.
        if let Some(old) = self.restored.take() {
            old.cancelled();
        }
    }
}

/// Belongs to the global and to its objects.
#[derive(Debug)]
struct ForProxy;

pub(super) fn announce(display: &DisplayHandle) {
    display.create_global::<State, DomaAppProxyV1, _>(1, ForProxy);
}

impl GlobalDispatch2<DomaAppProxyV1, State> for ForProxy {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        new: New<DomaAppProxyV1>,
        data: &mut DataInit<'_, State>,
    ) {
        data.init(new, ForProxy);
    }

    fn can_view(&self, client: &Client) -> bool {
        clients::is_proxy(client)
    }
}

impl Dispatch2<DomaAppProxyV1, State> for ForProxy {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &DomaAppProxyV1,
        request: Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        match request {
            Request::SetProcess { process } => {
                if clients::speaks_for(client, process) && !clients::is_sandboxed(client) {
                    state.recognize_clipboard_helper(client);
                }
            }
            Request::SetWindow {
                toplevel, number, ..
            } => {
                let toplevel = state.protocols.xdg_shell.get_toplevel(&toplevel);
                if let Some(toplevel) = toplevel {
                    state.proxy_numbers(toplevel.wl_surface(), number);
                }
            }
            Request::RestoreSelection { source, .. } => state.restore_clipboard(source),
            Request::Destroy => {}
        }
    }
}

impl State {
    fn restore_clipboard(&mut self, source: WlDataSource) {
        let proxied = &mut self.thirdparty.proxy;
        if proxied.copied || proxied.restored.is_some() {
            return source.cancelled();
        }
        let types = source.metadata().unwrap_or_default().mime_types;
        proxied.restored = Some(source.clone());
        let seat = self.seat.handle().clone();
        self.note_copied(SelectionTarget::Clipboard, types.clone(), source.client());
        set_data_device_selection(
            &self.display_handle,
            &seat,
            types,
            Provider::Restored(Restored(source)),
        );
    }

    /// Its app has gone, and what it had copied with it.
    pub(crate) fn forget_dead_clipboard(&mut self) {
        let restored = &mut self.thirdparty.proxy.restored;
        if restored.take_if(|source| !source.is_alive()).is_some() {
            let seat = self.seat.handle().clone();
            clear_data_device_selection(&self.display_handle, &seat);
            self.note_copied(SelectionTarget::Clipboard, Vec::new(), None);
        }
    }
}
