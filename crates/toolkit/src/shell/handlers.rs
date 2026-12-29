//! What Wayland tells this program. Here it is only passed on.

use smithay_client_toolkit::{
    activation::{ActivationHandler, RequestData},
    compositor::CompositorHandler,
    data_device_manager::{
        WritePipe,
        data_device::DataDeviceHandler,
        data_offer::{DataOfferHandler, DragOffer},
        data_source::DataSourceHandler,
    },
    output::{OutputHandler, OutputState},
    primary_selection::{
        device::PrimarySelectionDeviceHandler, selection::PrimarySelectionSourceHandler,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::SeatState,
    session_lock::{
        SessionLock, SessionLockHandler, SessionLockSurface, SessionLockSurfaceConfigure,
    },
    shell::{
        wlr_layer::{LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::{
            popup::{Popup, PopupConfigure, PopupHandler},
            window::{Window, WindowConfigure, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler},
};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    protocol::{
        wl_callback::{self, WlCallback},
        wl_data_device::WlDataDevice,
        wl_data_device_manager::DndAction,
        wl_data_source::WlDataSource,
        wl_output::{Transform, WlOutput},
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::{
            wp_fractional_scale_manager_v1::{self, WpFractionalScaleManagerV1},
            wp_fractional_scale_v1::{self, WpFractionalScaleV1},
        },
        idle_inhibit::zv1::client::{
            zwp_idle_inhibit_manager_v1::{self, ZwpIdleInhibitManagerV1},
            zwp_idle_inhibitor_v1::{self, ZwpIdleInhibitorV1},
        },
        keyboard_shortcuts_inhibit::zv1::client::{
            zwp_keyboard_shortcuts_inhibit_manager_v1::{
                self, ZwpKeyboardShortcutsInhibitManagerV1,
            },
            zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
        },
        pointer_gestures::zv1::client::zwp_pointer_gestures_v1::{self, ZwpPointerGesturesV1},
        primary_selection::zv1::client::{
            zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
            zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
        },
        viewporter::client::{
            wp_viewport::{self, WpViewport},
            wp_viewporter::{self, WpViewporter},
        },
    },
    xdg::{
        dialog::v1::client::{
            xdg_dialog_v1::{self, XdgDialogV1},
            xdg_wm_dialog_v1::{self, XdgWmDialogV1},
        },
        foreign::zv2::client::{
            zxdg_exported_v2::{self, ZxdgExportedV2},
            zxdg_exporter_v2::{self, ZxdgExporterV2},
            zxdg_imported_v2::{self, ZxdgImportedV2},
            zxdg_importer_v2::{self, ZxdgImporterV2},
        },
        system_bell::v1::client::xdg_system_bell_v1::{self, XdgSystemBellV1},
        toplevel_icon::v1::client::{
            xdg_toplevel_icon_manager_v1::{self, XdgToplevelIconManagerV1},
            xdg_toplevel_icon_v1::{self, XdgToplevelIconV1},
        },
        toplevel_tag::v1::client::xdg_toplevel_tag_manager_v1::{self, XdgToplevelTagManagerV1},
    },
};

use super::{Shell, desktop::SyncRound, surfaces::Role};
use crate::{geometry::Point, host::Display};

impl Shell {
    fn by_role(&self, is_it: impl Fn(&Role) -> bool) -> Option<usize> {
        self.shown.iter().position(|shown| is_it(&shown.role))
    }

    pub(super) fn output_scales(&self) -> impl Iterator<Item = f32> + '_ {
        self.outputs
            .outputs()
            .filter_map(|output| self.outputs.info(&output))
            .map(|info| info.scale_factor.max(1) as f32)
    }

    pub(super) fn output_named(&self, name: &str) -> Option<WlOutput> {
        self.outputs.outputs().find(|output| {
            self.outputs
                .info(output)
                .is_some_and(|info| info.name.as_deref() == Some(name))
        })
    }

    pub(super) fn read_displays(&mut self) {
        let displays = self.displays(None);
        self.host.set_displays(displays);
    }

    fn displays(&self, without: Option<&WlOutput>) -> Vec<Display> {
        self.outputs
            .outputs()
            .filter(|output| Some(output) != without)
            .filter_map(|output| self.outputs.info(&output))
            .map(|info| {
                let size = info.logical_size.or_else(|| {
                    let mode = info.modes.iter().find(|mode| mode.current)?;
                    let scale = info.scale_factor.max(1);
                    Some((mode.dimensions.0 / scale, mode.dimensions.1 / scale))
                });
                let (width, height) = size.unwrap_or((1440, 900));
                Display {
                    name: info.name.unwrap_or_else(|| format!("display-{}", info.id)),
                    size: (width as f32, height as f32),
                }
            })
            .collect()
    }
}

impl CompositorHandler for Shell {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        // Only for compositors that know whole numbers. The others say it more exactly.
        if self.fractions.is_none()
            && let Some(at) = self.by_surface(surface)
        {
            self.rescaled(at, factor.max(1) as f32);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        if let Some(at) = self.by_surface(surface) {
            self.shown[at].frame_pending = false;
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        let name = self.outputs.info(output).and_then(|info| info.name);
        if let Some(at) = self.by_surface(surface) {
            let id = self.shown[at].id;
            if let Some(at) = self.host.at(id) {
                self.host.wins[at].display = name;
            }
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl OutputHandler for Shell {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.read_displays();
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {
        self.read_displays();
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        let displays = self.displays(Some(&output));
        self.host.set_displays(displays);
    }
}

impl WindowHandler for Shell {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        let found = self.by_role(|role| matches!(role, Role::Window(own) if own == window));
        if let Some(at) = found {
            let id = self.shown[at].id;
            self.host.close_wanted(id);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let found = self.by_role(|role| matches!(role, Role::Window(own) if own == window));
        let Some(at) = found else { return };
        let id = self.shown[at].id;
        let Some(win) = self.host.win(id) else { return };
        let own = if self.shown[at].configured {
            win.size
        } else {
            self.host.wanted_size(id)
        };
        let resizable = self.host.win(id).is_some_and(|win| win.spec.resizable);
        let size = match configure.new_size {
            (None, None) => own,
            (width, height) => (
                width.map_or(own.0, |px| px.get() as f32),
                height.map_or(own.1, |px| px.get() as f32),
            ),
        };
        let by_person = resizable && size != own;
        self.set_hidden(at, configure.state.contains(suspended()));
        self.host.set_maximized(id, configure.is_maximized());
        self.configured(at, Some(size), by_person);
    }
}

fn suspended() -> smithay_client_toolkit::reexports::csd_frame::WindowState {
    smithay_client_toolkit::reexports::csd_frame::WindowState::SUSPENDED
}

impl PopupHandler for Shell {
    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        popup: &Popup,
        configure: PopupConfigure,
    ) {
        let found = self.by_role(|role| matches!(role, Role::Popup(own) if own == popup));
        let Some(at) = found else { return };
        let (id, scale) = (self.shown[at].id, self.shown[at].scale);
        let around = self
            .host
            .win(id)
            .and_then(|win| self.host.win(win.parent?))
            .filter(|parent| parent.is_see_through() && parent.parent.is_none())
            .map_or(Point::default(), |parent| {
                Point::new(parent.around[3], parent.around[0])
            });
        if let Some(at) = self.host.at(id) {
            let px = |logical: i32| (logical as f32 * scale).round() as i32;
            let win = &mut self.host.wins[at];
            win.shown_at = Point::new(
                px(configure.position.0 - around.x),
                px(configure.position.1 - around.y),
            );
            win.tree_changed = true;
        }
        let size = (configure.width > 0 && configure.height > 0)
            .then_some((configure.width as f32, configure.height as f32));
        self.configured(at, size, false);
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        let found = self.by_role(|role| matches!(role, Role::Popup(own) if own == popup));
        if let Some(at) = found {
            let id = self.shown[at].id;
            self.host.menu_gone(id);
        }
    }
}

impl LayerShellHandler for Shell {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let found = self.by_role(|role| matches!(role, Role::Bar(own) if own == layer));
        if let Some(at) = found {
            // Its display is gone. Once there is one again, it comes back.
            let id = self.shown[at].id;
            self.close(id);
            self.host.shown_elsewhere(id);
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let found = self.by_role(|role| matches!(role, Role::Bar(own) if own == layer));
        let Some(at) = found else { return };
        let id = self.shown[at].id;
        let Some(win) = self.host.win(id) else { return };
        let [top, right, bottom, left] = win.around.map(|px| px as f32);
        let own = win.size;
        let (width, height) = configure.new_size;
        let size = (
            if width == 0 {
                own.0
            } else {
                (width as f32 - left - right).max(1.0)
            },
            if height == 0 {
                own.1
            } else {
                (height as f32 - top - bottom).max(1.0)
            },
        );
        self.configured(at, Some(size), false);
    }
}

impl SessionLockHandler for Shell {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {}

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, lock: SessionLock) {
        if lock.is_locked() {
            // It showed the picture that comes when nobody is there, and somebody came. The desktop has opened the session by
            // itself, and there is nothing left to do.
            tracing::info!("the desktop ended the lock");
            self.exit = Some(0);
            return;
        }
        // Somebody else holds the lock, or this program isn't allowed to have it. It must not look as if it were
        // locked, and it must not open anything either.
        self.fail("The desktop refused to be locked by this program.");
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: SessionLockSurface,
        configure: SessionLockSurfaceConfigure,
        _: u32,
    ) {
        if let Some(at) = self.by_surface(surface.wl_surface()) {
            let (width, height) = configure.new_size;
            self.configured(at, Some((width as f32, height as f32)), false);
        }
    }
}

impl ShmHandler for Shell {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ActivationHandler for Shell {
    type RequestUdata = u64;

    fn new_token(&mut self, token: String, data: &RequestData<u64>) {
        self.host.token(data.udata, token);
    }
}

impl DataSourceHandler for Shell {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        form: Option<String>,
    ) {
        self.drag_would(source, Some(form.is_some()), None);
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        form: String,
        pipe: WritePipe,
    ) {
        if let Some(pipe) = self.give_dragged(source, &form, pipe) {
            self.give(source, &form, pipe);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        // Another program copied something.
        let own = self.clipboard.own.as_ref();
        if own.is_some_and(|(own, _)| own.inner() == source) {
            self.clipboard.own = None;
            self.clipboard.private = None;
            // An app may go on without a window for as long as others can paste what it copied.
            self.clipboard_changed();
        }
        self.drag_is_over(source);
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        self.drag_is_over(source);
    }

    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &WlDataSource,
        does: DndAction,
    ) {
        self.drag_would(source, None, Some(does == DndAction::Copy));
    }
}

impl PrimarySelectionDeviceHandler for Shell {
    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpPrimarySelectionDeviceV1,
    ) {
    }
}

impl PrimarySelectionSourceHandler for Shell {
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
        form: String,
        pipe: WritePipe,
    ) {
        let own = self.clipboard.marked.as_ref();
        if own.is_some_and(|(own, _)| own.inner() == source) {
            self.give_marked(&form, pipe);
        }
    }

    fn cancelled(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        // Something is selected in another program.
        let own = self.clipboard.marked.as_ref();
        if own.is_some_and(|(own, _)| own.inner() == source) {
            self.clipboard.marked = None;
        }
    }
}

impl DataDeviceHandler for Shell {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        self.drag_enters(surface, x, y);
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.drag_leaves();
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        self.drag_moves(x, y);
    }

    // It is read only when somebody pastes, not whenever something is copied.
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.clipboard_changed();
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.drag_drops();
    }
}

impl DataOfferHandler for Shell {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl ProvidesRegistryState for Shell {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_registry!(Shell);
smithay_client_toolkit::delegate_dispatch2!(Shell);

impl Dispatch<WpFractionalScaleV1, WlSurface> for Shell {
    fn event(
        shell: &mut Shell,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        surface: &WlSurface,
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(at) = shell.by_surface(surface)
        {
            shell.rescaled(at, scale as f32 / 120.0);
        }
    }
}

impl Dispatch<WlCallback, SyncRound> for Shell {
    fn event(
        shell: &mut Shell,
        _: &WlCallback,
        event: wl_callback::Event,
        round: &SyncRound,
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            shell.round_done(*round);
        }
    }
}

impl Dispatch<ZxdgExportedV2, u64> for Shell {
    fn event(
        shell: &mut Shell,
        _: &ZxdgExportedV2,
        event: zxdg_exported_v2::Event,
        asked: &u64,
        _: &Connection,
        _: &QueueHandle<Shell>,
    ) {
        if let zxdg_exported_v2::Event::Handle { handle } = event {
            shell.host.token(*asked, handle);
        }
    }
}

/// Things that have nothing to say.
macro_rules! silent {
    ($($kind:ty => $event:ty),* $(,)?) => {$(
        impl Dispatch<$kind, ()> for Shell {
            fn event(_: &mut Shell, _: &$kind, _: $event, _: &(), _: &Connection, _: &QueueHandle<Shell>) {}
        }
    )*};
}

silent! {
    WpViewporter => wp_viewporter::Event,
    WpViewport => wp_viewport::Event,
    ZxdgExporterV2 => zxdg_exporter_v2::Event,
    ZxdgImporterV2 => zxdg_importer_v2::Event,
    // It says when the other window is gone. Then this one goes on without it.
    ZxdgImportedV2 => zxdg_imported_v2::Event,
    WpFractionalScaleManagerV1 => wp_fractional_scale_manager_v1::Event,
    XdgToplevelTagManagerV1 => xdg_toplevel_tag_manager_v1::Event,
    // It says which sizes are shown. Icons go by their names here.
    XdgToplevelIconManagerV1 => xdg_toplevel_icon_manager_v1::Event,
    XdgToplevelIconV1 => xdg_toplevel_icon_v1::Event,
    XdgWmDialogV1 => xdg_wm_dialog_v1::Event,
    XdgDialogV1 => xdg_dialog_v1::Event,
    XdgSystemBellV1 => xdg_system_bell_v1::Event,
    ZwpPointerGesturesV1 => zwp_pointer_gestures_v1::Event,
    ZwpIdleInhibitManagerV1 => zwp_idle_inhibit_manager_v1::Event,
    ZwpIdleInhibitorV1 => zwp_idle_inhibitor_v1::Event,
    ZwpKeyboardShortcutsInhibitManagerV1 => zwp_keyboard_shortcuts_inhibit_manager_v1::Event,
    ZwpKeyboardShortcutsInhibitorV1 => zwp_keyboard_shortcuts_inhibitor_v1::Event,
}
