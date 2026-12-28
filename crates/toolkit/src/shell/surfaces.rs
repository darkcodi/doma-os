//! Windows, menus, bars and lock screens as Wayland knows them.

use std::time::{Duration, Instant};

use smithay_client_toolkit::{
    compositor::{FrameCallbackData, Region as SurfaceRegion},
    session_lock::{SessionLock, SessionLockSurface},
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer as WaylandLayer, LayerSurface},
        xdg::{
            XdgPositioner, XdgSurface,
            popup::Popup,
            window::{Window, WindowDecorations},
        },
    },
};
use wayland_client::{
    Proxy,
    protocol::{wl_shm::Format, wl_surface::WlSurface},
};
use wayland_protocols::{
    wp::{
        fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1,
        idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1,
        keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
        viewporter::client::wp_viewport::WpViewport,
    },
    xdg::{
        foreign::zv2::client::zxdg_exported_v2::ZxdgExportedV2,
        shell::client::xdg_positioner::{Anchor as Corner, ConstraintAdjustment, Gravity},
    },
};

use super::{Shell, buffers::Buffers};
use crate::{
    app::{Bar, BarKeyboard, Extent, Kind, Layer},
    geometry::{Point, Rect},
    host::{Content, WinId},
    paint::Canvas,
    style::Len,
};

pub(super) enum Role {
    Window(Window),
    Popup(Popup),
    Bar(LayerSurface),
    /// Only kept: when it goes, so does the surface.
    Lock(#[allow(dead_code)] SessionLockSurface),
}

/// While something changes all the time and a window waits for its picture, its tree is made this often.
const DESCRIBED_EVERY: Duration = Duration::from_millis(100);

/// A window as it is shown.
pub(super) struct Shown {
    pub id: WinId,
    pub role: Role,
    pub surface: WlSurface,
    viewport: Option<WpViewport>,
    fraction: Option<WpFractionalScaleV1>,
    pub scale: f32,
    /// The compositor has said how large it may be. Nothing is shown before.
    pub configured: bool,
    /// The icon that the compositor knows of, by its name.
    icon: Option<String>,
    full_screen: bool,
    /// As long as it is there, the display stays on.
    awake: Option<ZwpIdleInhibitorV1>,
    /// The last picture isn't on the display yet, so another one would be in vain.
    pub frame_pending: bool,
    /// Draw at once, because the compositor waits for the new size.
    pub hurry: bool,
    /// Nobody can see it.
    pub hidden: bool,
    buffers: Option<Buffers>,
    /// When its view was made last.
    built: Instant,
    /// It holds the keyboard until it is closed, as menus do.
    pub grabs: bool,
    pub inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    /// Lets another program show a dialog of this window. That ends when this goes.
    pub exported: Option<ZxdgExportedV2>,
    /// The app wants every key while this has the keyboard, and hears when one is let go.
    pub all_keys: bool,
    /// The size that the compositor was asked for. For bars and for what hangs on a window.
    asked: Option<(u32, u32)>,
    /// What the compositor was told about a bar. Telling it again would only wake it up.
    dress: Option<Dress>,
}

/// Where a bar is and how large.
#[derive(Clone, Copy, PartialEq)]
struct Dress {
    layer: WaylandLayer,
    anchor: Anchor,
    margin: [i32; 4],
    keeps_free: i32,
    keyboard: KeyboardInteractivity,
    size: (u32, u32),
}

impl Drop for Shown {
    fn drop(&mut self) {
        // Before the surface itself, which goes with the role.
        if let Some(inhibitor) = self.inhibitor.take() {
            inhibitor.destroy();
        }
        if let Some(awake) = self.awake.take() {
            awake.destroy();
        }
        if let Some(fraction) = self.fraction.take() {
            fraction.destroy();
        }
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
    }
}

impl Shown {
    pub fn commit(&self) {
        self.surface.commit();
    }
}

fn on_wayland(layer: Layer) -> WaylandLayer {
    match layer {
        Layer::Background => WaylandLayer::Background,
        Layer::Bottom => WaylandLayer::Bottom,
        Layer::Top => WaylandLayer::Top,
        Layer::Overlay => WaylandLayer::Overlay,
    }
}

impl Shell {
    pub(super) fn shown(&self, id: WinId) -> Option<usize> {
        self.shown.iter().position(|shown| shown.id == id)
    }

    pub(super) fn by_surface(&self, surface: &WlSurface) -> Option<usize> {
        self.shown
            .iter()
            .position(|shown| shown.surface == *surface)
    }

    /// Creates the surface for a window. It gets its picture once the compositor has answered.
    pub(super) fn open(&mut self, id: WinId) {
        let Some(win) = self.host.win(id) else { return };
        let spec = win.spec.clone();
        if let Kind::Bar(bar) = &spec.kind
            && let Some(name) = &bar.display
            && self.output_named(name).is_none()
        {
            self.host.waits_for_display(id);
            return;
        }
        let is_menu = !matches!(win.content, Content::App);
        // Menus are drawn at the scale of their window from the start, so that they don't jump.
        let parent = win.parent.or_else(|| match &spec.kind {
            Kind::Popup { parent, .. } | Kind::Dialog { parent } => {
                self.host.by_key(parent).map(|win| win.id)
            }
            _ => None,
        });
        let parent = parent.and_then(|parent| self.shown(parent));
        let scale = parent.map_or(self.usual_scale(), |parent| self.shown[parent].scale);
        if let Some(at) = self.host.at(id) {
            self.host.wins[at].scale = scale;
        }
        let surface = self.compositor.create_surface(&self.qh);
        let fraction = self
            .fractions
            .as_ref()
            .filter(|_| self.viewporter.is_some())
            .map(|manager| manager.get_fractional_scale(&surface, &self.qh, surface.clone()));
        let viewport = self
            .viewporter
            .as_ref()
            .filter(|_| fraction.is_some())
            .map(|manager| manager.get_viewport(&surface, &self.qh, ()));
        let size = self.host.wanted_size(id);
        let mut grabs = false;
        let role = match &spec.kind {
            Kind::Window | Kind::Dialog { .. } => {
                // Otherwise some desktops would draw a second frame.
                let frame = match spec.own_frame {
                    true => WindowDecorations::ClientOnly,
                    false => WindowDecorations::RequestServer,
                };
                let window = self.xdg.create_window(surface.clone(), frame, &self.qh);
                window.set_app_id(self.host.info.id);
                if let Some(tags) = &self.tags {
                    // The compositor joins the window and its tree by this, and remembers its place.
                    tags.set_toplevel_tag(window.xdg_toplevel(), spec.key.clone());
                }
                if let Some(Role::Window(parent)) = parent.map(|at| &self.shown[at].role) {
                    window.set_parent(Some(parent));
                }
                // A question that belongs to no window still looks like one: its title only has the button to close it.
                if let (Kind::Dialog { .. }, None, Some(dialogs)) =
                    (&spec.kind, parent, &self.dialogs)
                {
                    let dialog = dialogs.get_xdg_dialog(window.xdg_toplevel(), &self.qh, ());
                    dialog.set_modal();
                }
                if let (Some(importer), Some(handle)) = (&self.importer, &spec.of_another) {
                    // Not destroyed: that would part the two again.
                    let other = importer.import_toplevel(handle.clone(), &self.qh, ());
                    other.set_parent_of(&surface);
                }
                Some(Role::Window(window))
            }
            Kind::Popup { anchor, .. } => {
                match self.open_popup(id, &surface, parent, anchor, size, is_menu) {
                    Some((popup, grabbed)) => {
                        grabs = grabbed;
                        Some(Role::Popup(popup))
                    }
                    None => {
                        self.host.menu_gone(id);
                        None
                    }
                }
            }
            Kind::Bar(bar) => self.open_bar(&surface, bar).map(Role::Bar),
            Kind::Lock => self.open_lock(&surface, &spec.key).map(Role::Lock),
        };
        let Some(role) = role else { return };
        let hangs = matches!(role, Role::Popup(_));
        let shown = Shown {
            id,
            role,
            surface,
            viewport,
            fraction,
            scale,
            configured: false,
            icon: None,
            full_screen: false,
            awake: None,
            frame_pending: false,
            hurry: false,
            hidden: false,
            buffers: None,
            built: Instant::now(),
            grabs,
            inhibitor: None,
            exported: None,
            all_keys: false,
            asked: at_least_one(size).filter(|_| hangs),
            dress: None,
        };
        let is_lock = matches!(shown.role, Role::Lock(_));
        self.shown.push(shown);
        self.changed(id);
        self.dress_bar(id);
        if let (Some(activation), Some(token)) = (&self.activation, self.start_token.take()) {
            let surface = &self.shown[self.shown.len() - 1].surface;
            activation.activate::<Shell>(surface, token);
        }
        if !is_lock && let Some(at) = self.shown(id) {
            // Without a picture: the compositor answers with the size.
            self.shown[at].commit();
        }
    }

    /// The scale of the only display, or 1 until the compositor says something else.
    fn usual_scale(&self) -> f32 {
        let mut scales = self
            .shown
            .iter()
            .map(|shown| shown.scale)
            .chain(self.output_scales());
        scales.next().unwrap_or(1.0)
    }

    fn open_popup(
        &mut self,
        id: WinId,
        surface: &WlSurface,
        parent: Option<usize>,
        anchor: &str,
        size: (f32, f32),
        is_menu: bool,
    ) -> Option<(Popup, bool)> {
        let at = parent?;
        let position = self.position(id, at, anchor, size, is_menu)?;
        let parent = &self.shown[at];
        let win = self.host.win(id)?;
        let xdg_parent = match &parent.role {
            Role::Window(window) => Some(window.xdg_surface().clone()),
            Role::Popup(popup) => Some(popup.xdg_surface().clone()),
            Role::Bar(_) => None,
            Role::Lock(_) => return None,
        };
        let popup = Popup::from_surface(
            xdg_parent.as_ref(),
            &position,
            &self.qh,
            surface.clone(),
            &self.xdg,
        )
        .inspect_err(|error| tracing::error!("A menu can't be opened: {error}"))
        .ok()?;
        if let Role::Bar(layer) = &parent.role {
            layer.get_popup(popup.xdg_popup());
        }
        // Only a person's click or key makes a menu hold the keyboard and the pointer, and not a test that opens one by name.
        // Before the first commit, or the compositor ends the connection. A tooltip takes nothing.
        // One that hangs on a menu does what that does: without its hold, the compositor would let go of everything.
        let grabs = match parent.role {
            Role::Popup(_) => parent.grabs,
            _ => parent.grabs || self.by_person,
        };
        let helps = matches!(win.content, Content::Tip(_)) || self.host.only_helps(id);
        let grabs = grabs && !helps;
        match &self.seat {
            // The compositor keeps the number of a tap on `Super` to itself. It only asks who has the keyboard.
            Some(seat) if grabs => {
                let serial = self.serial.unwrap_or_default();
                popup.xdg_popup().grab(&seat.seat, serial);
                Some((popup, true))
            }
            _ => Some((popup, false)),
        }
    }

    /// Where something that hangs on a window should go. `anchor` is the control a popup hangs on. Menus know their
    /// place themselves.
    fn position(
        &self,
        id: WinId,
        parent: usize,
        anchor: &str,
        size: (f32, f32),
        is_menu: bool,
    ) -> Option<XdgPositioner> {
        let parent = &self.shown[parent];
        let above = self.host.win(parent.id)?;
        let win = self.host.win(id)?;
        let (hangs_on, side) = if is_menu {
            let side = matches!(above.content, Content::Menu);
            (win.anchor, side)
        } else {
            let element = above
                .elements
                .iter()
                .find(|element| element.view.id == anchor)?;
            let corner = above.corner();
            (element.rect.translate(-corner.x, -corner.y), false)
        };
        let scale = parent.scale;
        let logical = |px: i32| (px as f32 / scale).round() as i32;
        // A layer has no window geometry, so places count from the corner of its shadow.
        let around = if matches!(parent.role, Role::Bar(_)) {
            Point::new(above.around[3], above.around[0])
        } else {
            Point::default()
        };
        let place = Rect::from_edges(
            logical(hangs_on.x) + around.x,
            logical(hangs_on.y) + around.y,
            logical(hangs_on.right()) + around.x,
            logical(hangs_on.bottom()) + around.y,
        );
        let position = XdgPositioner::new(&self.xdg).ok()?;
        position.set_size((size.0 as i32).max(1), (size.1 as i32).max(1));
        position.set_anchor_rect(place.x, place.y, place.width.max(1), place.height.max(1));
        position.set_gravity(Gravity::BottomRight);
        if side {
            position.set_anchor(Corner::TopRight);
            position.set_constraint_adjustment(
                ConstraintAdjustment::FlipX | ConstraintAdjustment::SlideY,
            );
        } else {
            position.set_anchor(Corner::BottomLeft);
            position.set_constraint_adjustment(
                ConstraintAdjustment::FlipY
                    | ConstraintAdjustment::SlideX
                    | ConstraintAdjustment::SlideY,
            );
        }
        Some(position)
    }

    /// A menu or popup has another size, so the compositor finds the best place for it again. True if nothing should be
    /// shown until it has answered.
    fn finds_place(&mut self, at: usize) -> bool {
        let shown = &self.shown[at];
        let Role::Popup(popup) = &shown.role else {
            return false;
        };
        let popup = popup.clone();
        let Some(win) = self.host.win(shown.id) else {
            return false;
        };
        let (id, size) = (win.id, win.size);
        if shown.asked == at_least_one(size) || popup.xdg_popup().version() < 3 {
            return false;
        }
        let is_menu = !matches!(win.content, Content::App);
        let (above, anchor) = match &win.spec.kind {
            Kind::Popup { parent, anchor } => (
                win.parent.or(self.host.by_key(parent).map(|win| win.id)),
                anchor.clone(),
            ),
            _ => (win.parent, String::new()),
        };
        let position = above
            .and_then(|above| self.shown(above))
            .and_then(|above| self.position(id, above, &anchor, size, is_menu));
        let Some(position) = position else {
            return false;
        };
        popup.reposition(&position, 0);
        self.shown[at].asked = at_least_one(size);
        self.shown[at].configured = false;
        true
    }

    fn open_bar(&mut self, surface: &WlSurface, bar: &Bar) -> Option<LayerSurface> {
        let Some(layers) = &self.layers else {
            self.fail("This desktop has no place for the parts of Doma's desktop.");
            return None;
        };
        let output = bar
            .display
            .as_deref()
            .and_then(|name| self.output_named(name));
        Some(layers.create_layer_surface(
            &self.qh,
            surface.clone(),
            on_wayland(bar.layer),
            Some(bar.name.clone()),
            output.as_ref(),
        ))
    }

    /// Tells the compositor where a bar is and how large, if that is news.
    fn dress_bar(&mut self, id: WinId) {
        let (Some(at), Some(win)) = (self.shown(id), self.host.win(id)) else {
            return;
        };
        let (Role::Bar(layer), Kind::Bar(bar)) = (&self.shown[at].role, &win.spec.kind) else {
            return;
        };
        let sides = [Anchor::TOP, Anchor::RIGHT, Anchor::BOTTOM, Anchor::LEFT];
        let anchor = sides
            .into_iter()
            .zip(bar.sides)
            .filter(|(_, held)| *held)
            .fold(Anchor::empty(), |all, (side, _)| all | side);
        let display = self.host.display_of(win);
        let margin = |side: usize| {
            let along = if side.is_multiple_of(2) {
                display.1
            } else {
                display.0
            };
            let own = match bar.margins[side] {
                Len::Auto => 0.0,
                Len::Px(px) => px,
                Len::Part(part) => along * part,
            };
            // The room for the shadow is outside.
            own.round() as i32 - win.around[side]
        };
        let (width, height) = win.canvas_logical();
        let stretches = |a: usize, b: usize| bar.sides[a] && bar.sides[b];
        let fixed = matches!(win.spec.size, Extent::Fixed(..));
        // 0 takes the whole side it is stretched along.
        let size = (
            if stretches(1, 3) && (fixed || matches!(win.spec.size, Extent::Fit)) {
                0
            } else {
                (width as u32).max(1)
            },
            if stretches(0, 2) {
                0
            } else {
                (height as u32).max(1)
            },
        );
        let dress = Dress {
            layer: on_wayland(bar.layer),
            anchor,
            margin: [0, 1, 2, 3].map(margin),
            keeps_free: if bar.keeps_free < 0.0 {
                -1
            } else {
                bar.keeps_free.round() as i32
            },
            keyboard: match bar.keyboard {
                BarKeyboard::None => KeyboardInteractivity::None,
                BarKeyboard::OnDemand => KeyboardInteractivity::OnDemand,
                BarKeyboard::Exclusive => KeyboardInteractivity::Exclusive,
            },
            size,
        };
        if self.shown[at].dress == Some(dress) {
            return;
        }
        let [top, right, bottom, left] = dress.margin;
        layer.set_layer(dress.layer);
        layer.set_anchor(dress.anchor);
        layer.set_margin(top, right, bottom, left);
        layer.set_exclusive_zone(dress.keeps_free);
        layer.set_keyboard_interactivity(dress.keyboard);
        layer.set_size(size.0, size.1);
        self.shown[at].asked = Some(size);
        self.shown[at].dress = Some(dress);
    }

    fn open_lock(&mut self, surface: &WlSurface, key: &str) -> Option<SessionLockSurface> {
        self.follow_lock();
        let display = key.rsplit_once('@').map(|(_, display)| display);
        let output = display.and_then(|name| self.output_named(name))?;
        let lock = self.lock.as_ref()?;
        Some(lock.create_lock_surface(surface.clone(), &output, &self.qh))
    }

    /// Locks as soon as the app lists a lock screen, and unlocks once it stops doing so. There is no other way to get
    /// to `unlock`: not when a display is unplugged, and not when the program ends.
    pub(super) fn follow_lock(&mut self) {
        let wanted = self.host.wants_lock();
        if wanted && self.lock.is_none() && self.exit.is_none() {
            match self.locks.lock(&self.qh) {
                Ok(lock) => self.lock = Some(lock),
                Err(error) => self.fail(&format!("The session can't be locked: {error}")),
            }
        }
        if !wanted
            && self.lock.as_ref().is_some_and(SessionLock::is_locked)
            && let Some(lock) = self.lock.take()
        {
            lock.unlock();
            // Only after this has arrived may the program end.
            let _ = self.conn.roundtrip();
        }
    }

    /// Something the program can't do without is missing.
    pub(super) fn fail(&mut self, why: &str) {
        tracing::error!("{why}");
        self.exit = Some(1);
    }

    /// The title, or something else that isn't in the picture.
    pub(super) fn changed(&mut self, id: WinId) {
        let Some(at) = self.shown(id) else { return };
        // The compositor hasn't answered a new window yet, so its size is the one that it asks for.
        let asked = (!self.shown[at].configured).then(|| self.host.wanted_size(id));
        let Some(win) = self.host.win(id) else { return };
        let Role::Window(window) = &self.shown[at].role else {
            self.dress_bar(id);
            // Its place isn't in the picture. If that stays the same, nothing else would tell the compositor.
            if self.shown[at].configured && matches!(self.shown[at].role, Role::Bar(_)) {
                self.shown[at].commit();
            }
            return;
        };
        let spec = &win.spec;
        window.set_title(spec.title.clone());
        let least = (spec.min_size.0 as u32, spec.min_size.1 as u32);
        if spec.resizable {
            window.set_min_size(Some(least).filter(|least| *least != (0, 0)));
            window.set_max_size(None);
        } else {
            let own = asked.unwrap_or(win.size);
            let own = (own.0 as u32, own.1 as u32);
            window.set_min_size(Some(own));
            window.set_max_size(Some(own));
        }
        if self.shown[at].full_screen != spec.full_screen {
            match spec.full_screen {
                true => window.set_fullscreen(None),
                false => window.unset_fullscreen(),
            }
        }
        let full_screen = spec.full_screen;
        let awake = self.awake.as_ref().filter(|_| spec.keeps_awake);
        let awake = awake.map(|manager| (manager, self.shown[at].surface.clone()));
        if self.shown[at].icon != spec.icon
            && let Some(icons) = &self.icons
        {
            let icon = spec.icon.clone().map(|name| {
                let icon = icons.create_icon(&self.qh, ());
                icon.set_name(name);
                icon
            });
            icons.set_icon(window.xdg_toplevel(), icon.as_ref());
            if let Some(icon) = icon {
                icon.destroy();
            }
            self.shown[at].icon = spec.icon.clone();
            // It counts from the next commit on. A new window makes one anyway.
            if self.shown[at].configured {
                self.shown[at].commit();
            }
        }
        self.shown[at].full_screen = full_screen;
        match (awake, &self.shown[at].awake) {
            (Some((manager, surface)), None) => {
                self.shown[at].awake = Some(manager.create_inhibitor(&surface, &self.qh, ()));
            }
            (None, Some(awake)) => {
                awake.destroy();
                self.shown[at].awake = None;
            }
            _ => {}
        }
    }

    /// The content wants another size.
    pub(super) fn resize(&mut self, id: WinId) {
        let size = self.host.wanted_size(id);
        let Some(at) = self.shown(id) else { return };
        let scale = self.shown[at].scale;
        match &self.shown[at].role {
            Role::Window(_) => {
                self.host.configure(id, size, scale, false);
                self.shown[at].hurry = true;
                self.changed(id);
            }
            Role::Popup(_) => {
                self.host.configure(id, size, scale, false);
                self.shown[at].hurry = true;
            }
            Role::Bar(_) => {
                self.host.configure(id, size, scale, false);
                self.dress_bar(id);
                self.shown[at].hurry = true;
            }
            Role::Lock(_) => {}
        }
    }

    pub(super) fn close(&mut self, id: WinId) {
        let Some(at) = self.shown(id) else { return };
        if self.keyboard_on == Some(id) {
            self.keyboard_on = None;
        }
        self.shown.remove(at);
        // Its field is gone with it, and the next window may have none.
        self.write_in(id, None);
    }

    /// The compositor says how large the window is.
    pub(super) fn configured(&mut self, at: usize, size: Option<(f32, f32)>, by_person: bool) {
        let shown = &mut self.shown[at];
        shown.configured = true;
        shown.hurry = true;
        let (id, scale) = (shown.id, shown.scale);
        let size = size.unwrap_or_else(|| self.host.wanted_size(id));
        self.host.configure(id, size, scale, by_person);
    }

    /// The window is on a display with another scale.
    pub(super) fn rescaled(&mut self, at: usize, scale: f32) {
        if self.shown[at].scale == scale || scale <= 0.0 {
            return;
        }
        self.shown[at].scale = scale;
        let id = self.shown[at].id;
        if self.shown[at].configured {
            let size = self.host.win(id).map_or((1.0, 1.0), |win| win.size);
            self.host.configure(id, size, scale, false);
        } else if let Some(at) = self.host.at(id) {
            self.host.wins[at].scale = scale;
        }
        self.shown[at].hurry = true;
    }

    /// Draws a window if something in it is different and the compositor is ready for it. True if it did.
    pub(super) fn show(&mut self, id: WinId) -> bool {
        let Some(at) = self.shown(id) else {
            return false;
        };
        if !self.shown[at].configured {
            return false;
        }
        let waits =
            (self.shown[at].frame_pending || self.shown[at].hidden) && !self.shown[at].hurry;
        if waits {
            // The tree has to be right even if the picture comes later, or never because something covers the window. While
            // something changes all the time, that is done a few times in a second.
            if self.host.describing {
                match DESCRIBED_EVERY.checked_sub(self.shown[at].built.elapsed()) {
                    Some(rest) => self.host.look_again(rest),
                    None => {
                        self.shown[at].built = Instant::now();
                        self.host.build(id);
                    }
                }
            }
            return false;
        }
        self.shown[at].built = Instant::now();
        self.host.build(id);
        if self.shown[at].buffers.is_none() && self.host.not_yet(id) {
            return false;
        }
        if self.finds_place(at) {
            return false;
        }
        self.present(at)
    }

    fn present(&mut self, at: usize) -> bool {
        let id = self.shown[at].id;
        let Some(win) = self.host.win(id) else {
            return false;
        };
        let (canvas, logical, around, scale) = (
            win.canvas_size(),
            win.canvas_logical(),
            win.around,
            win.scale,
        );
        let (content, see_through) = (win.size, win.is_see_through());
        let format = if see_through {
            Format::Abgr8888
        } else {
            Format::Xbgr8888
        };
        // A bar whose shadow or content became larger has to ask first.
        let wanted = self.shown[at].asked;
        if matches!(self.shown[at].role, Role::Bar(_)) {
            self.dress_bar(id);
            if self.shown[at].asked != wanted {
                self.shown[at].commit();
            }
        }
        let shown = &mut self.shown[at];
        let fits = shown
            .buffers
            .as_mut()
            .is_some_and(|buffers| buffers.fits(canvas, format) || buffers.resize(canvas, format));
        if !fits {
            shown.buffers = Buffers::new(&self.shm, canvas, format);
        }
        let Some(buffers) = &mut shown.buffers else {
            return false;
        };
        let is_new = buffers.is_new();
        if is_new {
            self.host.damage_all(id);
        }
        if self.host.win(id).is_none_or(|win| win.damage.is_empty()) {
            shown.hurry = false;
            return false;
        }
        // While the compositor reads both pictures, wait. It says so when it has read one, and that wakes the loop.
        let Some(free) = buffers.free() else {
            return false;
        };
        let Some((pixels, behind)) = buffers.canvas(free) else {
            return false;
        };
        let mut picture = Canvas {
            pixels,
            size: canvas,
        };
        let damage = self.host.paint(id, &mut picture, &behind);
        let Some(buffer) = buffers.shown(free, &damage) else {
            return false;
        };
        let surface = &shown.surface;
        if let Err(error) = buffer.attach_to(surface) {
            tracing::error!("A picture can't be shown: {error}");
            return false;
        }
        for rect in damage.rects() {
            surface.damage_buffer(rect.x, rect.y, rect.width, rect.height);
        }
        if let Some(viewport) = &shown.viewport {
            viewport.set_destination((logical.0 as i32).max(1), (logical.1 as i32).max(1));
        } else {
            surface.set_buffer_scale((scale.round() as i32).max(1));
        }
        let place = (
            around[3],
            around[0],
            (content.0 as i32).max(1),
            (content.1 as i32).max(1),
        );
        if is_new {
            if let Ok(region) = SurfaceRegion::new(&self.compositor) {
                region.add(place.0, place.1, place.2, place.3);
                if see_through {
                    // Clicks on the shadow go to what is below.
                    surface.set_input_region(Some(region.wl_region()));
                } else {
                    surface.set_opaque_region(Some(region.wl_region()));
                }
            }
            if let Role::Popup(popup) = &shown.role {
                popup
                    .xdg_surface()
                    .set_window_geometry(place.0, place.1, place.2, place.3);
            }
        }
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        surface.commit();
        shown.frame_pending = true;
        shown.hurry = false;
        true
    }

    /// Compares what a window shows with a picture that is drawn anew.
    pub(super) fn repaint(&mut self, id: WinId) -> Option<(usize, u8)> {
        let (_, fresh) = self.host.paint_all(id)?;
        let at = self.shown(id)?;
        let shown = self.shown[at].buffers.as_mut()?.latest()?;
        Some(crate::harness::differences(shown, &fresh))
    }

    /// Nobody sees the window, or somebody sees it again.
    pub(super) fn set_hidden(&mut self, at: usize, hidden: bool) {
        if std::mem::replace(&mut self.shown[at].hidden, hidden) != hidden {
            let id = self.shown[at].id;
            self.host.set_shown(id, !hidden);
        }
        if hidden && let Some(buffers) = &mut self.shown[at].buffers {
            buffers.shrink();
        }
    }

    pub(super) fn all_keys(&mut self, id: WinId, all: bool) {
        let Some(at) = self.shown(id) else { return };
        self.shown[at].all_keys = all;
        if let Some(old) = self.shown[at].inhibitor.take() {
            old.destroy();
        }
        if let (true, Some(manager), Some(seat)) = (all, &self.inhibit, &self.seat) {
            let surface = &self.shown[at].surface;
            self.shown[at].inhibitor =
                Some(manager.inhibit_shortcuts(surface, &seat.seat, &self.qh, ()));
        }
    }
}

/// A size as the protocol wants it.
fn at_least_one(size: (f32, f32)) -> Option<(u32, u32)> {
    Some(((size.0 as u32).max(1), (size.1 as u32).max(1)))
}
