//! Dragging something out of a window, into another one or into another program.

use calloop::channel::{Event, channel};
use smithay_client_toolkit::data_device_manager::{
    WritePipe, data_offer::DragOffer, data_source::DragSource,
};
use wayland_client::{
    Proxy,
    protocol::{
        wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_shm::Format,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

use super::{
    Shell,
    buffers::Buffers,
    clipboard::{read_all, write_all},
};
use crate::{collections::Carried, geometry::Region, host::WinId};

/// How far the picture hangs from the pointer, right and down.
const HANGS: (i32, i32) = (8, 4);

/// What this program drags.
struct Out {
    /// Dropping it ends the drag.
    source: DragSource,
    carried: Carried,
    /// What the window below says: whether it takes it, and whether it copies it.
    taken: bool,
    copied: bool,
    icon: WlSurface,
    viewport: Option<WpViewport>,
    /// The compositor reads the picture as long as the drag goes on.
    _buffers: Option<Buffers>,
    scale: f32,
}

impl Drop for Out {
    fn drop(&mut self) {
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
        self.icon.destroy();
    }
}

/// What the shell knows about dragging.
#[derive(Default)]
pub(super) struct Dragging {
    out: Option<Out>,
    /// The window it is over, whoever drags.
    over: Option<WinId>,
}

impl Shell {
    /// Lets the compositor take over what the pointer began in this window. Without a compositor that can do it, the
    /// pointer goes on within the window.
    pub(super) fn drag(&mut self, id: WinId) {
        let carried = self.host.drag().and_then(|drag| drag.carried.clone());
        let (Some(carried), Some(at)) = (carried, self.shown(id)) else {
            return;
        };
        let device = self.seat.as_ref().and_then(|seat| seat.device.as_ref());
        let (Some(manager), Some(device), Some(serial)) = (&self.copying, device, self.serial)
        else {
            return;
        };
        let forms: Vec<&str> = carried
            .forms
            .iter()
            .map(|(form, _)| form.as_str())
            .collect();
        let actions = DndAction::Copy | DndAction::Move;
        let source = manager.create_drag_and_drop_source(&self.qh, forms, actions);
        let icon = self.compositor.create_surface(&self.qh);
        source.start_drag(device, &self.shown[at].surface, Some(&icon), serial);
        let scale = self.shown[at].scale;
        let mut out = Out {
            source,
            carried,
            taken: true,
            copied: false,
            icon,
            viewport: None,
            _buffers: None,
            scale,
        };
        self.dress(&mut out, scale);
        self.dragging.out = Some(out);
    }

    /// Draws what hangs on the pointer.
    fn dress(&mut self, out: &mut Out, scale: f32) {
        let Some((size, picture)) = self.host.drag_picture(scale) else {
            return;
        };
        let Some(mut buffers) = Buffers::new(&self.shm, size, Format::Abgr8888) else {
            return;
        };
        let Some(free) = buffers.free() else { return };
        if let Some((pixels, _)) = buffers.canvas(free)
            && pixels.len() >= picture.len()
        {
            pixels[..picture.len()].copy_from_slice(&picture);
        }
        let surface = &out.icon;
        let Some(buffer) = buffers.shown(free, &Region::new()) else {
            return;
        };
        if let Err(error) = buffer.attach_to(surface) {
            tracing::debug!("nothing hangs on the pointer: {error}");
            return;
        }
        surface.damage_buffer(0, 0, size.width, size.height);
        let logical = |px: i32| ((px as f32 / scale).round() as i32).max(1);
        match &self.viewporter {
            Some(viewporter) => {
                let viewport = out
                    .viewport
                    .get_or_insert_with(|| viewporter.get_viewport(surface, &self.qh, ()));
                viewport.set_destination(logical(size.width), logical(size.height));
            }
            None => surface.set_buffer_scale((scale.round() as i32).max(1)),
        }
        // Counted from where it was before.
        if surface.version() >= 5 && out._buffers.is_none() {
            surface.offset(HANGS.0, HANGS.1);
        }
        surface.commit();
        out._buffers = Some(buffers);
    }

    /// The window below says what it would do with it. A sign at the pointer shows that.
    pub(super) fn drag_would(
        &mut self,
        source: &WlDataSource,
        taken: Option<bool>,
        copied: Option<bool>,
    ) {
        let Some(mut out) = self.dragging.out.take() else {
            return;
        };
        if out.source.inner() == source {
            out.taken = taken.unwrap_or(out.taken);
            out.copied = copied.unwrap_or(out.copied);
            if self.host.drag_does(out.copied, !out.taken) {
                let scale = out.scale;
                self.dress(&mut out, scale);
            }
        }
        self.dragging.out = Some(out);
    }

    /// The person changed their mind, or it is over.
    pub(super) fn stop_dragging(&mut self) {
        self.dragging.out = None;
    }

    fn offer(&self) -> Option<DragOffer> {
        let device = self.seat.as_ref()?.device.as_ref()?;
        device.data().drag_offer()
    }

    pub(super) fn drag_enters(&mut self, surface: &WlSurface, x: f64, y: f64) {
        let Some(offer) = self.offer() else { return };
        self.dragging.over = self.by_surface(surface).map(|at| self.shown[at].id);
        self.host
            .drag_enters(offer.with_mime_types(<[String]>::to_vec));
        self.drag_moves(x, y);
    }

    pub(super) fn drag_moves(&mut self, x: f64, y: f64) {
        let Some(id) = self.dragging.over else { return };
        let [top, _, _, left] = self.host.win(id).map_or([0; 4], |win| win.around);
        self.host
            .drag_moved(id, x - f64::from(left), y - f64::from(top));
    }

    pub(super) fn drag_leaves(&mut self) {
        self.dragging.over = None;
        self.host.drag_left();
    }

    /// Tells the program it comes from whether it would be taken here.
    pub(super) fn answer_drag(&mut self, form: Option<String>) {
        let Some(offer) = self.offer() else { return };
        let (actions, first) = match (&form, self.host.mods.ctrl) {
            (None, _) => (DndAction::None, DndAction::None),
            (Some(_), true) => (DndAction::Copy | DndAction::Move, DndAction::Copy),
            (Some(_), false) => (DndAction::Copy | DndAction::Move, DndAction::Move),
        };
        offer.accept_mime_type(offer.serial, form);
        offer.set_actions(actions, first);
    }

    pub(super) fn drag_drops(&mut self) {
        self.dragging.over = None;
        self.by_person = true;
        let Some(offer) = self.offer() else { return };
        let Some(mut landing) = self.host.drag_dropped() else {
            offer.destroy();
            return;
        };
        // Another program that offers a copy still needs its file.
        landing.copy = offer.selected_action == DndAction::Copy;
        if let Some(data) = landing.data.clone() {
            self.host.land(&landing, &data);
            offer.finish();
            offer.destroy();
            return;
        }
        let pipe = match offer.receive(landing.kind.clone()) {
            Ok(pipe) => pipe,
            Err(error) => {
                tracing::warn!("What was dropped can't be read: {error}");
                offer.destroy();
                return;
            }
        };
        // The other program may take its time, and must not hold up this one.
        let (sender, arriving) = channel();
        std::thread::spawn(move || {
            let _ = sender.send(read_all(pipe));
        });
        let arrives = self
            .events
            .insert_source(arriving, move |event, (), shell: &mut Shell| {
                let Event::Msg(data) = event else { return };
                match data {
                    Some(data) => {
                        shell.host.land(&landing, &data);
                        offer.finish();
                    }
                    None => tracing::warn!("The other program never sent what was dropped."),
                }
                offer.destroy();
            });
        if let Err(error) = arrives {
            tracing::error!("What was dropped can't be read: {error}");
        }
    }

    /// Another program wants what is dragged. Gives the pipe back if this isn't about dragging.
    pub(super) fn give_dragged(
        &self,
        source: &WlDataSource,
        form: &str,
        pipe: WritePipe,
    ) -> Option<WritePipe> {
        let Some(out) = self
            .dragging
            .out
            .as_ref()
            .filter(|out| out.source.inner() == source)
        else {
            return Some(pipe);
        };
        if let Some(data) = out.carried.data(form) {
            std::thread::spawn(move || write_all(pipe, &data));
        }
        None
    }

    /// The drag is over, one way or the other.
    pub(super) fn drag_is_over(&mut self, source: &WlDataSource) {
        let own = self.dragging.out.as_ref();
        if own.is_some_and(|out| out.source.inner() == source) {
            self.dragging.out = None;
            self.host.drag_ended();
        }
    }
}
