//! Places for the parts of the desktop: `zwlr_layer_shell_v1`.
//!
//! | Part | Layer | Keys |
//! | --- | --- | --- |
//! | Wallpaper and the icons on it | background | After a click |
//! | Taskbar | top | After a click |
//! | Notifications | overlay | None |
//! | Search | overlay | At once |
//! | Greeter | overlay | All of them |
//! | What an app may do | overlay, above everything | All of them |
//! | The list at a field of Firefox | overlay | None, see `list.rs` |
//!
//! A part that lies over everything and takes keys was called by the person, so it gets the keyboard as soon as it shows. One
//! that is always there has to be clicked first. Whoever has the keyboard loses it to the next click elsewhere, and knows by
//! that when to close. A window that opens by itself is no click: it takes the keyboard from the taskbar, but not from Search,
//! where somebody may be typing.
//!
//! **The question what an app may do** is `doma-ask`, and its answer opens the way to files. Nothing covers it, not even what is being
//! dragged. Everything else goes dark, which no app can imitate outside of its own window, and gets no clicks. Only a real
//! keyboard types in it.

use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::{LayerSurface, WindowSurfaceType, layer_map_for_output},
    output::Output,
    reexports::wayland_server::{
        DisplayHandle,
        protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    },
    wayland::{
        compositor::with_states,
        shell::wlr_layer::{
            KeyboardInteractivity, Layer, LayerSurface as Surface, LayerSurfaceData,
            WlrLayerShellHandler, WlrLayerShellState,
        },
    },
};

use crate::{clients, displays::set_scale, state::State};

/// What the taskbar calls itself.
const TASKBAR: &str = "taskbar";

/// The question what an app may do.
const ASK: &str = "ask";

#[derive(Debug, Default)]
pub(super) struct Layers {
    protocol: Option<WlrLayerShellState>,
    /// The ones with a picture.
    shown: Vec<WlSurface>,
}

pub(super) fn announce(display: &DisplayHandle) -> Layers {
    Layers {
        protocol: Some(WlrLayerShellState::new_with_filter::<State, _>(
            display,
            clients::is_part,
        )),
        shown: Vec::new(),
    }
}

impl State {
    /// The display that a person is looking at: the one with the active window, or else with the pointer.
    pub(super) fn display_in_use(&self) -> Option<Output> {
        let wm = &self.windows.wm;
        wm.active()
            .and_then(|id| wm.display_of(id))
            .and_then(|display| self.displays.named(&display.name))
            .or_else(|| self.displays.near(self.seat.pointer_location()))
            .cloned()
    }

    /// Parts of the desktop are told to close, and their programs make new ones where they are needed.
    pub(crate) fn close_layers(&self, output: &Output, which: impl Fn(&LayerSurface) -> bool) {
        let mut map = layer_map_for_output(output);
        let layers: Vec<_> = map.layers().filter(|layer| which(layer)).cloned().collect();
        for layer in layers {
            layer.layer_surface().send_close();
            map.unmap_layer(&layer);
        }
    }

    /// The unbound bar and its balloons follow the first display. Other bars have explicit outputs.
    pub(crate) fn bring_the_taskbar(&self) {
        for output in self.displays.outputs().skip(1) {
            self.close_layers(output, |layer| is_at_the_taskbar(layer.namespace()));
        }
    }

    /// Whether a part of the desktop has something to show.
    pub(crate) fn has_picture(&self, surface: &WlSurface) -> bool {
        self.desktop.layers.shown.contains(surface)
    }

    /// Whether the owner is being asked what an app may do. Nobody else gets keys or clicks then.
    pub(crate) fn is_asking(&self) -> bool {
        let shown = &self.desktop.layers.shown;
        !self.is_covered()
            && shown.iter().any(|surface| {
                let place = self.layer_of(surface);
                place.is_some_and(|(_, layer)| is_ask(&layer))
            })
    }

    /// A question is there now. What an app had open or had taken for itself would keep the keyboard from it.
    fn make_way_for_question(&mut self) {
        self.dismiss_popups();
        self.close_window_menu();
        self.cancel_window_switch();
        self.take_keys_from_input_method();
    }

    /// The parts that show something.
    pub(super) fn shown_layers(&self) -> impl Iterator<Item = LayerSurface> {
        let shown = self.desktop.layers.shown.iter();
        shown.filter_map(|surface| self.layer_of(surface).map(|(_, layer)| layer))
    }

    pub(crate) fn layer_of(&self, surface: &WlSurface) -> Option<(Output, LayerSurface)> {
        self.displays.outputs().find_map(|output| {
            let map = layer_map_for_output(output);
            let layer = map
                .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)?
                .clone();
            Some((output.clone(), layer))
        })
    }

    /// Does something to the layers of a display. Windows follow if there is more or less room for them afterwards.
    fn change_layers(
        &mut self,
        output: &Output,
        change: impl FnOnce(&mut smithay::desktop::LayerMap),
    ) {
        let (before, after) = {
            let mut map = layer_map_for_output(output);
            let before = map.non_exclusive_zone();
            change(&mut map);
            (before, map.non_exclusive_zone())
        };
        if before != after {
            self.arrange_windows();
        }
        self.layout_changed();
        self.redraw(output);
    }

    /// Whether a part that looks like a window has the keyboard, such as Search. There is only one title in front.
    pub(crate) fn is_search_in_front(&self) -> bool {
        let layer = self.focused_layer.as_ref();
        let place = layer.and_then(|surface| self.layer_of(surface));
        self.is_asking()
            || place
                .is_some_and(|(_, layer)| layer.layer() == Layer::Overlay && !is_taskbar(&layer))
    }

    /// A click on the taskbar gave it the keyboard, and what was clicked is about windows. The next key is for the active one.
    pub(crate) fn leave_taskbar(&mut self) {
        let layer = self.focused_layer.as_ref();
        let place = layer.and_then(|surface| self.layer_of(surface));
        if place.is_some_and(|(_, layer)| is_taskbar(&layer)) {
            self.focused_layer = None;
            self.layout_changed();
        }
    }

    /// A window has opened and should have the keyboard, unless a part has it that lies over everything. Then the window gets it
    /// after that one.
    pub(crate) fn leave_layer_for_new_window(&mut self) {
        let layer = self.focused_layer.as_ref();
        let place = layer.and_then(|surface| self.layer_of(surface));
        if place.is_none_or(|(_, layer)| layer.layer() != Layer::Overlay || is_taskbar(&layer)) {
            self.focused_layer = None;
        }
    }

    /// Something new on a surface that may be a layer, or its first commit. Returns whether it was one.
    pub(super) fn layer_committed(&mut self, surface: &WlSurface) -> bool {
        let Some((output, layer)) = self.layer_of(surface) else {
            return false;
        };
        let shown = &mut self.desktop.layers.shown;
        let before = shown.iter().position(|other| other == surface);
        let now = with_renderer_surface_state(surface, |state| state.buffer().is_some());
        let now = now.unwrap_or(false);
        match (before, now) {
            (None, true) => shown.push(surface.clone()),
            (Some(at), false) => drop(shown.swap_remove(at)),
            _ => {}
        }
        self.change_layers(&output, |map| {
            map.arrange();
        });

        let answered = with_states(surface, |states| {
            let data = states.data_map.get::<LayerSurfaceData>();
            data.and_then(|data| Some(data.lock().ok()?.initial_configure_sent))
        });
        // A part that took its picture away can show itself again, and says when.
        if before.is_none() && answered == Some(false) {
            // Before the size, or it would draw its first picture twice.
            set_scale(surface, &output);
            layer.layer_surface().send_configure();
        }
        match (before, now) {
            (None, true) if is_ask(&layer) => self.make_way_for_question(),
            (None, true)
                if layer.layer() == Layer::Overlay
                    && layer.cached_state().keyboard_interactivity
                        == KeyboardInteractivity::OnDemand =>
            {
                self.focus_layer(Some(surface.clone()));
            }
            (Some(_), false) if self.focused_layer.as_ref() == Some(surface) => {
                self.focus_layer(None);
            }
            _ => {}
        }
        true
    }
}

/// Whether it asks what an app may do. Only parts of the desktop have layers, so no app can call itself that.
pub(crate) fn is_ask(layer: &LayerSurface) -> bool {
    layer.namespace() == ASK
}

/// The taskbar lies over everything while somebody sees a window. Unlike other parts there, it has the keyboard only for as
/// long as it is used.
pub(crate) fn is_taskbar(layer: &LayerSurface) -> bool {
    layer.namespace() == TASKBAR || layer.namespace().starts_with("taskbar@")
}

/// The taskbar, the balloons that point at one of its signs, and the list behind `Super+P`.
fn is_at_the_taskbar(name: &str) -> bool {
    name == TASKBAR
        || name == "taskbar.balloon"
        || name == "taskbar.projection"
        || name.starts_with("notifications.")
}

impl State {
    /// The surface of the taskbar, on whatever display it is.
    pub(super) fn taskbar(&self) -> Option<WlSurface> {
        self.displays.outputs().find_map(|output| {
            let map = layer_map_for_output(output);
            let taskbar = map.layers().find(|layer| is_taskbar(layer))?;
            Some(taskbar.wl_surface().clone())
        })
    }
}

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        let protocol = &mut self.desktop.layers.protocol;
        // Only a program that has seen the announcement can get here.
        protocol.as_mut().expect("announced at the start")
    }

    fn new_layer_surface(
        &mut self,
        surface: Surface,
        wanted: Option<WlOutput>,
        _: Layer,
        name: String,
    ) {
        let output = match &wanted {
            // It is made for this display. On another one it would only be in the way.
            Some(wanted) => Output::from_resource(wanted)
                .filter(|output| self.displays.outputs().any(|other| other == output)),
            None if is_at_the_taskbar(&name) => self.displays.outputs().next().cloned(),
            None => self.display_in_use(),
        };
        let Some(output) = output else {
            tracing::debug!("There is no display for \"{name}\".");
            return surface.send_close();
        };
        let layer = LayerSurface::new(surface, name);
        if let Err(error) = layer_map_for_output(&output).map_layer(&layer) {
            tracing::warn!("\"{}\" can't be shown: {error}", layer.namespace());
            layer.layer_surface().send_close();
        }
    }

    fn layer_destroyed(&mut self, surface: Surface) {
        let root = surface.wl_surface();
        self.desktop.layers.shown.retain(|other| other != root);
        if self.focused_layer.as_ref() == Some(root) {
            self.focused_layer = None;
        }
        let place = self.displays.outputs().find_map(|output| {
            let map = layer_map_for_output(output);
            let layer = map.layers().find(|it| *it.layer_surface() == surface)?;
            Some((output.clone(), layer.clone()))
        });
        if let Some((output, layer)) = place {
            self.change_layers(&output, |map| map.unmap_layer(&layer));
        }
    }
}
