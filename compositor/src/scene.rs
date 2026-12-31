//! What is on the desktop, from front to back, and how it becomes a picture.
//!
//! [`State::items`] is the one list of everything that shows. Drawing, pictures for tests, finding what is under the pointer,
//! frame callbacks and the scale that surfaces are told all come from it.
//!
//! From the front: the cover, or else the question what an app may do with the dark behind it, the menu of a window and the box of `Alt+Tab`, the outline of the place where a dragged
//! window would go, what is being dragged, the overlay layer, the top layer, windows with their frames, the bottom layer and the
//! background. The top layer goes away on a display that a window fills, also while a dialog of that window is open. The pointer
//! is on top of it all, and right below it the rings that show where it is.
//!
//! What is open, such as a menu, a list or a tooltip, is above windows and layers, whoever it belongs to. [`State::pile`] is the
//! same list with these in their places, and whatever depends on what covers what asks that one.

use std::{rc::Rc, time::Duration};

use smithay::{
    backend::renderer::{
        ImportAll, ImportMem, Renderer, RendererSuper,
        element::{
            Element as _, Id, Kind, RenderElement, RenderElementStates, UnderlyingStorage,
            default_primary_scanout_output_compare,
            memory::MemoryRenderBufferRenderElement,
            render_elements,
            solid::SolidColorRenderElement,
            surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            texture::TextureRenderElement,
            utils::CropRenderElement,
        },
        utils::{CommitCounter, DamageSet, OpaqueRegions},
    },
    desktop::{
        LayerSurface, PopupKind, PopupManager, Window, layer_map_for_output,
        utils::{
            OutputPresentationFeedback, bbox_from_surface_tree,
            surface_presentation_feedback_flags_from_states, surface_primary_scanout_output,
            take_presentation_feedback_surface_tree, update_surface_primary_scanout_output,
            with_surfaces_surface_tree,
        },
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Buffer, IsAlive, Logical, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{SurfaceAttributes, with_states},
        shell::wlr_layer::Layer,
    },
};

use crate::{
    decor::{Dress, Fill, Paint},
    desktop::is_ask,
    state::State,
    windows::from_rect,
    wm::WindowId,
};

/// A window, as it is shown.
#[derive(Debug, Clone)]
pub struct Shown {
    pub id: WindowId,
    pub window: Window,
    /// The app's picture without shadows, on the desktop.
    pub content: Rectangle<i32, Logical>,
    /// The same with its frame.
    pub whole: Rectangle<i32, Logical>,
    /// The display it fills. What its picture leaves free is black.
    pub fullscreen: Option<Rectangle<i32, Logical>>,
    pub(crate) black: Fill,
    /// What its frame has to know. `None` if it has none, because it fills the screen.
    pub dress: Option<Dress>,
}

/// One thing on the desktop.
#[derive(Debug, Clone)]
pub enum Item {
    /// The lock screen or the greeter.
    Cover {
        output: Output,
        surface: WlSurface,
    },
    /// What is being dragged from one app to another.
    Dragged {
        surface: WlSurface,
        at: Point<i32, Logical>,
    },
    /// A part of the desktop: The taskbar, Search, balloons, the wallpaper.
    Layer {
        output: Output,
        layer: LayerSurface,
        area: Rectangle<i32, Logical>,
    },
    Window(Box<Shown>),
}

impl Item {
    /// The surface at its root, and where its corner is on the desktop.
    pub fn root(&self) -> Option<(WlSurface, Point<i32, Logical>)> {
        match self {
            Item::Cover { output, surface } => Some((surface.clone(), output.current_location())),
            Item::Dragged { surface, at } => Some((surface.clone(), *at)),
            Item::Layer { layer, area, .. } => Some((layer.wl_surface().clone(), area.loc)),
            Item::Window(shown) => shown.window.toplevel().map(|toplevel| {
                (
                    toplevel.wl_surface().clone(),
                    shown.content.loc - shown.window.geometry().loc,
                )
            }),
        }
    }

    /// Its popups, the one on top first, and where the corner of each surface is on the desktop.
    pub fn popups(&self) -> Vec<(PopupKind, Point<i32, Logical>)> {
        let origin = match self {
            Item::Cover { output, .. } => output.current_location(),
            Item::Dragged { .. } => return Vec::new(),
            Item::Layer { area, .. } => area.loc,
            Item::Window(shown) => shown.content.loc,
        };
        let Some((root, _)) = self.root() else {
            return Vec::new();
        };
        PopupManager::popups_for_surface(&root)
            .map(|(popup, offset)| {
                let at = origin + offset - popup.geometry().loc;
                (popup, at)
            })
            .collect()
    }

    /// Whether any of it can be on this part of the desktop. Generous, because popups reach beyond their window.
    pub fn may_touch(&self, area: Rectangle<i32, Logical>) -> bool {
        match self {
            Item::Cover { output, .. } | Item::Layer { output, .. } => {
                crate::displays::geometry(output).overlaps(area) || !self.popups().is_empty()
            }
            Item::Dragged { .. } => true,
            Item::Window(shown) => {
                // An app that draws its own shadow is larger than its content.
                let mut drawn = shown.window.bbox();
                drawn.loc += shown.content.loc - shown.window.geometry().loc;
                shown.whole.merge(drawn).overlaps(area) || !self.popups().is_empty()
            }
        }
    }

    /// What is seen of an app that draws a shadow around itself: only what is inside of its frame.
    fn cut(&self) -> Option<Rectangle<i32, Logical>> {
        let Item::Window(shown) = self else {
            return None;
        };
        let mut drawn = shown.window.bbox();
        drawn.loc += shown.content.loc - shown.window.geometry().loc;
        let is_larger = shown.dress.is_some() && !shown.content.contains_rect(drawn);
        is_larger.then_some(shown.content)
    }

    fn with_surfaces(
        &self,
        mut each: impl FnMut(&WlSurface, &smithay::wayland::compositor::SurfaceData),
    ) {
        for (popup, _) in self.popups() {
            with_surfaces_surface_tree(popup.wl_surface(), &mut each);
        }
        if let Some((root, _)) = self.root() {
            with_surfaces_surface_tree(&root, &mut each);
        }
    }
}

/// One step on the way from front to back: something that is open, or else the item itself. See [`State::pile`].
#[derive(Debug, Clone)]
pub(crate) struct Piece {
    pub item: Rc<Item>,
    /// A menu, a list or a tooltip of the item, and where the corner of its surface is on the desktop.
    pub popup: Option<(PopupKind, Point<i32, Logical>)>,
}

/// Which part of the desktop a picture shows.
#[derive(Debug, Clone, PartialEq)]
pub struct View {
    pub area: Rectangle<i32, Logical>,
    pub scale: f64,
    /// Whether the pointer is in the picture.
    pub cursor: bool,
    /// Local indicators never enter a portal picture.
    pub local: bool,
    /// Only this window with its frame and popups, also where others cover it.
    pub only: Option<WindowId>,
}

impl View {
    /// What a display shows.
    pub fn of(output: &Output) -> Self {
        View {
            area: crate::displays::geometry(output),
            scale: output.current_scale().fractional_scale(),
            cursor: true,
            local: true,
            only: None,
        }
    }

    fn place(&self, at: Point<i32, Logical>) -> Point<i32, Physical> {
        self.place_exactly(at.to_f64())
    }

    fn place_exactly(&self, at: Point<f64, Logical>) -> Point<i32, Physical> {
        (at - self.area.loc.to_f64())
            .to_physical(self.scale)
            .to_i32_round()
    }
}

/// A picture that keeps its pixels, whatever the scale of the display is. Used for text and cursors that were made for
/// exactly this scale, and would blur if they went through logical pixels.
#[derive(Debug)]
pub struct Exact<E> {
    element: E,
    /// See [`mark`].
    id: Id,
}

impl<E> Exact<E> {
    pub(crate) fn new(element: E, id: Id) -> Self {
        Exact { element, id }
    }
}

impl<E: smithay::backend::renderer::element::Element> smithay::backend::renderer::element::Element
    for Exact<E>
{
    fn id(&self) -> &Id {
        &self.id
    }

    fn current_commit(&self) -> CommitCounter {
        self.element.current_commit()
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.element.src()
    }

    fn transform(&self) -> Transform {
        self.element.transform()
    }

    fn geometry(&self, _: Scale<f64>) -> Rectangle<i32, Physical> {
        self.element.geometry(1.0.into())
    }

    fn damage_since(
        &self,
        _: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.element.damage_since(1.0.into(), commit)
    }

    fn opaque_regions(&self, _: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.element.opaque_regions(1.0.into())
    }

    fn alpha(&self) -> f32 {
        self.element.alpha()
    }

    fn kind(&self) -> Kind {
        self.element.kind()
    }
}

impl<R: Renderer, E: RenderElement<R>> RenderElement<R> for Exact<E> {
    fn draw(
        &self,
        frame: &mut R::Frame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&smithay::utils::user_data::UserDataMap>,
    ) -> Result<(), R::Error> {
        self.element
            .draw(frame, src, dst, damage, opaque_regions, cache)
    }

    fn underlying_storage(&self, renderer: &mut R) -> Option<UnderlyingStorage<'_>> {
        self.element.underlying_storage(renderer)
    }
}

render_elements! {
    /// Everything a picture is made of. A backend draws a list of these, the first one on top.
    pub Element<R> where R: ImportAll + ImportMem;
    Surface = WaylandSurfaceRenderElement<R>,
    Cut = CropRenderElement<WaylandSurfaceRenderElement<R>>,
    Picture = Exact<MemoryRenderBufferRenderElement<R>>,
    Fill = SolidColorRenderElement,
    Sheet = Exact<TextureRenderElement<R::TextureId>>,
}

impl State {
    /// Everything on the desktop, from front to back.
    pub fn items(&self) -> Vec<Item> {
        if let Some(cover) = &self.cover {
            return cover
                .surfaces
                .iter()
                .filter(|(_, surface)| surface.alive())
                .map(|(output, surface)| Item::Cover {
                    output: output.clone(),
                    surface: surface.clone(),
                })
                .collect();
        }
        let outputs: Vec<&Output> = self.displays.outputs().collect();
        let mut overlay = Vec::new();
        for output in &outputs {
            layers(output, Layer::Overlay, &mut overlay);
        }
        let is_question = |item: &Item| matches!(item, Item::Layer { layer, .. } if is_ask(layer));
        let (mut items, overlay): (Vec<Item>, Vec<Item>) =
            overlay.into_iter().partition(is_question);
        // Only the guard's own window may be on top. Another one could say something else there, while `Return` goes to the one below.
        items.sort_by_key(|item| {
            let client = item
                .root()
                .and_then(|(surface, _)| Resource::client(&surface));
            !client.is_some_and(|client| crate::clients::is_of_root(&client))
        });
        if let Some(icon) = &self.dragged
            && icon.surface.alive()
        {
            let hand = if self.cursor.visible {
                self.seat.pointer_location()
            } else {
                self.seat.finger_location()
            };
            items.push(Item::Dragged {
                surface: icon.surface.clone(),
                at: hand.to_i32_round() + icon.offset,
            });
        }
        let windows = self.shown_windows();
        items.extend(overlay);
        for output in &outputs {
            if self.windows.wm.covering(&output.name()).is_none() {
                layers(output, Layer::Top, &mut items);
            }
        }
        items.extend(
            windows
                .into_iter()
                .map(|shown| Item::Window(Box::new(shown))),
        );
        for layer in [Layer::Bottom, Layer::Background] {
            for output in &outputs {
                layers(output, layer, &mut items);
            }
        }
        items
    }

    /// The same with everything that is open, from front to back. A menu, a list or a tooltip is above all windows, the taskbar
    /// and the balloons, also if it belongs to the desktop or to a window further back. Only three things in front of its owner
    /// stay above it: what is being dragged, a question of Doma, which no app may cover, and a window that fills the display.
    pub(crate) fn pile(&self) -> Vec<Piece> {
        let items: Vec<Rc<Item>> = self.items().into_iter().map(Rc::new).collect();
        // What is open right in front of each item.
        let mut open = vec![Vec::new(); items.len()];
        for (index, item) in items.iter().enumerate() {
            for (popup, at) in item.popups() {
                let area = bbox_from_surface_tree(popup.wl_surface(), at);
                let place = items[..index]
                    .iter()
                    .rposition(|front| self.stays_above_popups(front, area))
                    .map_or(0, |front| front + 1);
                open[place].push(Piece {
                    item: item.clone(),
                    popup: Some((popup, at)),
                });
            }
        }
        let mut pile = Vec::new();
        for (open, item) in open.into_iter().zip(items) {
            pile.extend(open);
            pile.push(Piece { item, popup: None });
        }
        pile
    }

    /// Whether this covers a popup in that area, if the popup belongs to something further back.
    fn stays_above_popups(&self, front: &Item, area: Rectangle<i32, Logical>) -> bool {
        match front {
            Item::Dragged { .. } => true,
            Item::Cover { .. } => false,
            Item::Layer {
                layer, area: own, ..
            } => is_ask(layer) || own.overlaps(area) && self.is_question(front),
            Item::Window(shown) => match shown.fullscreen {
                Some(display) => display.overlaps(area),
                None => shown.whole.overlaps(area) && self.is_question(front),
            },
        }
    }

    /// The pictures that make up a view, the first one on top. This is the only place where anything gets into a picture.
    pub fn elements<R>(&mut self, renderer: &mut R, view: &View) -> Vec<Element<R>>
    where
        R: Renderer + ImportAll + ImportMem,
        <R as RendererSuper>::TextureId: Clone + Send + 'static,
    {
        let mut elements = Vec::new();
        if view.cursor {
            self.cursor_elements(renderer, view, &mut elements);
            let pointer = view.place_exactly(self.seat.pointer_location());
            if self.cover.is_none()
                && let Some((rings, middle)) = self.rings.picture(view.scale)
            {
                let at = pointer - middle;
                picture(renderer, at, rings, None, Kind::Unspecified, &mut elements);
            }
        }
        let sharing = if view.local && view.only.is_none() {
            self.sharing()
        } else {
            crate::sharing::Sharing::default()
        };
        for (index, strip) in sharing.strips.iter().enumerate() {
            if from_rect(strip.area).overlaps(view.area)
                && let Some(buffer) = self.decor.paint_sharing(
                    &strip.label,
                    &strip.action,
                    strip.area.width,
                    view.scale,
                )
            {
                picture(
                    renderer,
                    view.place(from_rect(strip.area).loc),
                    &buffer,
                    Some(index),
                    Kind::Unspecified,
                    &mut elements,
                );
            }
        }
        // Window edges belong at that window's depth. A different window can cover
        // an edge, but can never acquire a red outline by covering the shared one.
        let look = self.decor.sharing_look();
        let edge = look.size.sharing.edge as i32;
        let ink = look.color(doma_look::Paint::SharedEdge);
        let color = [ink.r, ink.g, ink.b, ink.a].map(|n| f32::from(n) / 255.);
        let edge_fill = self
            .desktop
            .shared_edge
            .get_or_insert_with(|| Fill::new(view.area, color))
            .clone();
        let outline =
            |renderer: &mut R, window: Option<WindowId>, elements: &mut Vec<Element<R>>| {
                let mut part = 0;
                for (_, r) in sharing.edges.iter().filter(|(id, _)| *id == window) {
                    let outer = if window.is_some() {
                        r.grown(crate::wm::Insets::new(edge, edge, edge, edge))
                    } else {
                        *r
                    };
                    let screen = view.area;
                    let Some(visible) = from_rect(outer).intersection(screen) else {
                        continue;
                    };
                    let mut paint = edge_fill.clone();
                    let (x, y) = (visible.loc.x, visible.loc.y);
                    let (w, h) = (visible.size.w, visible.size.h);
                    for (x, y, w, h) in [
                        (x, y, w, edge),
                        (x, y + h - edge, w, edge),
                        (x, y, edge, h),
                        (x + w - edge, y, edge, h),
                    ] {
                        paint.set(Rectangle::new((x, y).into(), (w, h).into()), color);
                        let id = mark(window.unwrap_or(WindowId(0)), &mut part);
                        self::paint(
                            renderer,
                            view,
                            Point::default(),
                            Paint::Fill(paint.clone()),
                            id,
                            elements,
                        );
                    }
                }
            };
        outline(renderer, None, &mut elements);
        // It is closed before the session is covered.
        if let Some(menu) = &self.seat.menu
            && view.only.is_none()
            && self.cover.is_none()
            && let Some(shown) = self.decor.paint_menu(menu, view.scale)
        {
            let at = view.place((menu.at.x, menu.at.y).into());
            picture(renderer, at, &shown, None, Kind::Unspecified, &mut elements);
        }
        if let Some(shown) = self
            .seat
            .switch
            .as_ref()
            .and_then(|switch| switch.shown.as_ref())
            && view.only.is_none()
            && self.cover.is_none()
            && let Some(painted) = self.decor.paint_switch(shown, view.scale)
        {
            let at = view.place((shown.corner.x, shown.corner.y).into());
            picture(
                renderer,
                at,
                &painted,
                None,
                Kind::Unspecified,
                &mut elements,
            );
        }
        if let Some(outline) = self.windows.wm.outline().map(from_rect)
            && view.only.is_none()
            && self.cover.is_none()
            && outline.overlaps(view.area)
        {
            let size = crate::wm::Size::new(outline.size.w, outline.size.h);
            let mut part = 0;
            for paint in self.decor.paint_outline(size, view.scale) {
                // No window has this number.
                let mark = mark(WindowId(0), &mut part);
                self::paint(renderer, view, outline.loc, paint, mark, &mut elements);
            }
        }
        for piece in self.pile() {
            let item = &*piece.item;
            match (item, view.only) {
                (Item::Window(shown), Some(only)) if shown.id == only => {}
                (_, Some(_)) => continue,
                (_, None) => {}
            }
            if let Some((popup, at)) = &piece.popup {
                tree(renderer, view, popup.wl_surface(), *at, None, &mut elements);
                continue;
            }
            if let Item::Layer { layer, .. } = item
                && is_ask(layer)
            {
                if let Some((root, at)) = item.root() {
                    tree(renderer, view, &root, at, item.cut(), &mut elements);
                }
                self.behind_question(renderer, view, &mut elements);
                continue;
            }
            if !item.may_touch(view.area) {
                continue;
            }
            if let Item::Window(shown) = item {
                outline(renderer, Some(shown.id), &mut elements);
            }
            let mut part = 0;
            if let Some((root, at)) = item.root() {
                tree(renderer, view, &root, at, item.cut(), &mut elements);
            }
            let Item::Window(shown) = item else {
                continue;
            };
            if let Some(dress) = &shown.dress {
                for paint in self.decor.paint(dress, view.scale) {
                    let mark = mark(shown.id, &mut part);
                    self::paint(
                        renderer,
                        view,
                        shown.content.loc,
                        paint,
                        mark,
                        &mut elements,
                    );
                }
            }
            if let Some(area) = shown.fullscreen
                && !shown.content.contains_rect(area)
            {
                let mut black = shown.black.clone();
                black.place(area);
                let paint = Paint::Fill(black);
                let mark = mark(shown.id, &mut part);
                self::paint(renderer, view, Point::default(), paint, mark, &mut elements);
            }
        }
        elements
    }

    /// Everything but the question goes dark, on every display.
    fn behind_question<R>(&mut self, renderer: &mut R, view: &View, elements: &mut Vec<Element<R>>)
    where
        R: Renderer + ImportAll + ImportMem,
        <R as RendererSuper>::TextureId: Clone + Send + 'static,
    {
        let look = self.decor.sharing_look();
        let ink = look.color(doma_look::Paint::BehindQuestion);
        let dark = [ink.r, ink.g, ink.b, ink.a].map(|n| f32::from(n) / 255.);
        let fill = &mut self.desktop.behind_question;
        let fill = fill.get_or_insert_with(|| Fill::new(view.area, dark));
        fill.set(view.area, dark);
        let paint = Paint::Fill(fill.clone());
        self::paint(renderer, view, Point::default(), paint, 0, elements);
    }

    fn cursor_elements<R>(&mut self, renderer: &mut R, view: &View, elements: &mut Vec<Element<R>>)
    where
        R: Renderer + ImportAll + ImportMem,
        <R as RendererSuper>::TextureId: Clone + Send + 'static,
    {
        let at = self.seat.pointer_location();
        match self.cursor.status() {
            CursorImageStatus::Hidden => {}
            CursorImageStatus::Surface(surface) => {
                if !surface.alive() {
                    self.cursor.wanted = CursorImageStatus::default_named();
                    return self.cursor_elements(renderer, view, elements);
                }
                let hotspot = cursor_hotspot(&surface);
                elements.extend(render_elements_from_surface_tree(
                    renderer,
                    &surface,
                    view.place_exactly(at - hotspot.to_f64()),
                    view.scale,
                    1.0,
                    Kind::Cursor,
                ));
            }
            CursorImageStatus::Named(icon) => {
                let now = Duration::from(self.clock.now());
                let (image, _) = self.cursor.image(icon, view.scale, now);
                let at = view.place_exactly(at) - image.hotspot;
                picture(renderer, at, &image.picture, None, Kind::Cursor, elements);
            }
        }
    }

    /// How long until the pointer's picture changes by itself on this display. `None` almost always.
    pub(crate) fn cursor_moves_in(&mut self, output: &Output) -> Option<Duration> {
        let CursorImageStatus::Named(icon) = self.cursor.status() else {
            return None;
        };
        let at = self.seat.pointer_location();
        if !crate::displays::geometry(output).to_f64().contains(at) {
            return None;
        }
        let now = Duration::from(self.clock.now());
        let scale = output.current_scale().fractional_scale();
        self.cursor.image(icon, scale, now).1
    }

    /// Runs something on every surface that belongs to what shows: windows, popups, layers, the cover and the pointer.
    pub(crate) fn for_each_surface(
        &self,
        mut each: impl FnMut(&WlSurface, &smithay::wayland::compositor::SurfaceData),
    ) {
        for item in self.items() {
            item.with_surfaces(&mut each);
        }
        if let CursorImageStatus::Surface(surface) = self.cursor.status()
            && surface.alive()
        {
            with_surfaces_surface_tree(&surface, &mut each);
        }
    }

    /// After a drawing: lets the programs whose pictures were in it draw the next one, and collects who wants to know when it
    /// was on the screen. What isn't visible hears nothing, so a hidden window rests. Returns whether anybody was told.
    pub(crate) fn answer_programs(
        &mut self,
        output: &Output,
        states: &RenderElementStates,
        submitted: bool,
    ) -> (bool, OutputPresentationFeedback) {
        let now = Duration::from(self.clock.now()).as_millis() as u32;
        let mut feedback = OutputPresentationFeedback::new(output);
        let mut told = false;
        let lit: Vec<Output> = self.displays.outputs().cloned().collect();
        self.for_each_surface(|surface, data| {
            let main = update_surface_primary_scanout_output(
                surface,
                output,
                data,
                None,
                states,
                |main, had, output, has| match lit.contains(main) {
                    true => default_primary_scanout_output_compare(main, had, output, has),
                    // One that went dark draws no more, so nobody hears there that the surface has left.
                    false => output,
                },
            );
            if main.as_ref() != Some(output) {
                return;
            }
            let mut attributes = data.cached_state.get::<SurfaceAttributes>();
            for callback in attributes.current().frame_callbacks.drain(..) {
                callback.done(now);
                told = true;
            }
        });
        if submitted {
            for item in self.items() {
                let roots = item
                    .popups()
                    .into_iter()
                    .map(|(popup, _)| popup.wl_surface().clone())
                    .chain(item.root().map(|(root, _)| root));
                for root in roots {
                    take_presentation_feedback_surface_tree(
                        &root,
                        &mut feedback,
                        surface_primary_scanout_output,
                        |surface, _| {
                            surface_presentation_feedback_flags_from_states(surface, None, states)
                        },
                    );
                }
            }
        }
        (told, feedback)
    }
}

/// Where a cursor made by an app points.
pub(crate) fn cursor_hotspot(surface: &WlSurface) -> Point<i32, Logical> {
    with_states(surface, |states| {
        states
            .data_map
            .get::<CursorImageSurfaceData>()
            .and_then(|data| data.lock().ok().map(|attributes| attributes.hotspot))
            .unwrap_or_default()
    })
}

fn layers(output: &Output, layer: Layer, items: &mut Vec<Item>) {
    let corner = output.current_location();
    let map = layer_map_for_output(output);
    // The one that came last lies on top.
    for surface in map.layers_on(layer).rev() {
        // One without a picture isn't there yet, or not any more. It mustn't get clicks or keys.
        if let Some(mut area) = map.layer_geometry(surface).filter(|area| !area.is_empty()) {
            area.loc += corner;
            items.push(Item::Layer {
                output: output.clone(),
                layer: surface.clone(),
                area,
            });
        }
    }
}

fn tree<R>(
    renderer: &mut R,
    view: &View,
    surface: &WlSurface,
    at: Point<i32, Logical>,
    within: Option<Rectangle<i32, Logical>>,
    elements: &mut Vec<Element<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    <R as RendererSuper>::TextureId: Clone + Send + 'static,
{
    let place = view.place(at);
    let kind = Kind::Unspecified;
    let Some(within) = within else {
        elements.extend(render_elements_from_surface_tree(
            renderer, surface, place, view.scale, 1.0, kind,
        ));
        return;
    };
    let within =
        Rectangle::from_extremities(view.place(within.loc), view.place(within.loc + within.size));
    let all: Vec<WaylandSurfaceRenderElement<R>> =
        render_elements_from_surface_tree(renderer, surface, place, view.scale, 1.0, kind);
    // The shadow is in the window's own surface. What an app has put onto that may reach beyond the window on purpose.
    let own = Id::from_wayland_resource(surface);
    elements.extend(all.into_iter().filter_map(|element| {
        if *element.id() != own {
            return Some(Element::Surface(element));
        }
        CropRenderElement::from_element(element, view.scale, within).map(Element::Cut)
    }));
}

/// Windows share their pictures, and a long edge has the same one several times. The damage tracker takes all of them for one
/// thing, and overlooks it when some go while others stay. So each gets a number of its own.
fn mark(window: WindowId, part: &mut usize) -> usize {
    *part += 1;
    ((window.0 as usize) << 16) | *part
}

fn paint<R>(
    renderer: &mut R,
    view: &View,
    content: Point<i32, Logical>,
    paint: Paint,
    mark: usize,
    elements: &mut Vec<Element<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    <R as RendererSuper>::TextureId: Clone + Send + 'static,
{
    match paint {
        Paint::Fill(fill) => {
            let (id, commit, area, color) = fill.parts();
            // From edge to edge, so that it meets the content without a gap at any scale.
            let start = view.place(content + area.loc);
            let end = view.place(content + area.loc + area.size);
            elements.push(Element::Fill(SolidColorRenderElement::new(
                id.namespaced(mark),
                Rectangle::from_extremities(start, end),
                commit,
                color,
                Kind::Unspecified,
            )));
        }
        Paint::Picture { at, picture } => {
            let at = view.place(content + at);
            self::picture(
                renderer,
                at,
                &picture,
                Some(mark),
                Kind::Unspecified,
                elements,
            );
        }
        Paint::Edge {
            from,
            to,
            beyond,
            picture,
            skip,
        } => {
            let start = view.place(content + from) - Point::new(beyond.left, beyond.top);
            let end = view.place(content + to) + Point::new(beyond.right, beyond.bottom);
            let size = end - start;
            if size.x <= 0 || size.y <= 0 {
                return;
            }
            let size = Size::<i32, Logical>::new(size.x, size.y);
            let part = Rectangle::new(Point::new(skip.x, skip.y), size).to_f64();
            match MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                start.to_f64(),
                &picture,
                None,
                Some(part),
                Some(size),
                Kind::Unspecified,
            ) {
                Ok(element) => elements.push(Element::Picture(Exact {
                    id: element.id().namespaced(mark),
                    element,
                })),
                Err(error) => tracing::warn!("A part of a frame can't be drawn: {error}"),
            }
        }
    }
}

fn picture<R>(
    renderer: &mut R,
    at: Point<i32, Physical>,
    picture: &smithay::backend::renderer::element::memory::MemoryRenderBuffer,
    mark: Option<usize>,
    kind: Kind,
    elements: &mut Vec<Element<R>>,
) where
    R: Renderer + ImportAll + ImportMem,
    <R as RendererSuper>::TextureId: Clone + Send + 'static,
{
    match MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        at.to_f64(),
        picture,
        None,
        None,
        None,
        kind,
    ) {
        Ok(element) => elements.push(Element::Picture(Exact {
            id: match mark {
                Some(mark) => element.id().namespaced(mark),
                None => element.id().clone(),
            },
            element,
        })),
        Err(error) => tracing::warn!("A picture can't be drawn: {error}"),
    }
}
