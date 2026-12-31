//! Sharing a display or one window: `ext_foreign_toplevel_list_v1`, `ext_image_capture_source_v1` and
//! `ext_image_copy_capture_v1`. The portal uses them for screenshots and calls.
//!
//! Only parts of the desktop see these protocols. An ordinary app has to ask the portal, and the portal asks the owner.
//!
//! What is never in a shared picture:
//!
//! - **The lock screen and everything behind it.** Sharing ends as soon as the session is covered, and doesn't come back.
//! - **A question for the owner** that asks for a yes or a password. While one shows, a shared display keeps its last picture.
//! - **The frames of other windows.** One window is its content, without the frame, and also without what lies over it.
//!
//! The first picture comes at once. After that, a new one is made only when something was drawn, so sharing a still screen
//! costs nothing.

use std::time::Duration;

use smithay::{
    backend::renderer::utils::{CommitCounter, with_renderer_surface_state},
    desktop::utils::with_surfaces_surface_tree,
    output::{Output, WeakOutput},
    reexports::wayland_server::{
        DisplayHandle, Resource, backend::ObjectId, protocol::wl_shm::Format,
    },
    utils::{Buffer, Physical, Size, Transform},
    wayland::{
        foreign_toplevel_list::{
            ForeignToplevelHandle, ForeignToplevelListHandler, ForeignToplevelListState,
        },
        image_capture_source::{
            ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler,
            OutputCaptureSourceState, ToplevelCaptureSourceHandler, ToplevelCaptureSourceState,
        },
        image_copy_capture::{
            BufferConstraints, CaptureFailureReason, Frame, ImageCopyCaptureHandler,
            ImageCopyCaptureState, Session, SessionRef,
        },
        shm::with_buffer_contents_mut,
    },
};

use crate::{
    clients::{is_part, may_look},
    desktop::is_ask,
    picture::{Picture, PictureError},
    scene::{Item, View},
    seat::{Owner, Under},
    state::State,
    wm::WindowId,
};

/// What asks the owner something, as it names itself.
const QUESTION: &str = "confirm";

/// The bytes a picture can be made of: red or blue first, with opacity or without.
const FORMATS: [Format; 4] = [
    Format::Xrgb8888,
    Format::Argb8888,
    Format::Xbgr8888,
    Format::Abgr8888,
];

/// Somebody who sees a display or a window.
#[derive(Debug)]
struct Share {
    session: Session,
    /// A picture is wanted as soon as there is a new one.
    waiting: Option<Frame>,
    /// Something was drawn since the last picture.
    fresh: bool,
    /// What the window looked like in the last one.
    seen: Vec<(ObjectId, CommitCounter)>,
}

#[derive(Debug)]
pub struct Capture {
    list: ForeignToplevelListState,
    outputs: OutputCaptureSourceState,
    windows: ToplevelCaptureSourceState,
    copies: ImageCopyCaptureState,
    listed: Vec<(WindowId, ForeignToplevelHandle)>,
    shares: Vec<Share>,
}

impl Capture {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        Capture {
            list: ForeignToplevelListState::new_with_filter::<State>(display, may_look),
            outputs: OutputCaptureSourceState::new_with_filter::<State, _>(display, may_look),
            windows: ToplevelCaptureSourceState::new_with_filter::<State, _>(display, may_look),
            copies: ImageCopyCaptureState::new_with_filter::<State, _>(display, may_look),
            listed: Vec::new(),
            shares: Vec::new(),
        }
    }
}

/// What is shared.
#[derive(Debug, Clone)]
enum Target {
    Display(Output),
    Window(WindowId),
}

/// The name of a window in the list. It stays the same for as long as the window is open.
pub fn identifier(id: WindowId) -> String {
    format!("window-{id}")
}

fn target(source: &ImageCaptureSource) -> Option<Target> {
    let data = source.user_data();
    if let Some(output) = data.get::<WeakOutput>() {
        return output.upgrade().map(Target::Display);
    }
    data.get::<WindowId>().copied().map(Target::Window)
}

fn size(view: &View) -> Size<i32, Buffer> {
    let size: Size<i32, Physical> = view
        .area
        .size
        .to_f64()
        .to_physical(view.scale)
        .to_i32_round();
    (size.w, size.h).into()
}

fn constraints(view: &View) -> BufferConstraints {
    BufferConstraints {
        size: size(view),
        shm: FORMATS.to_vec(),
        dma: None,
    }
}

/// One row of a picture in the order of bytes that `format` asks for.
fn row(pixels: &[u8], format: Format, into: &mut Vec<u8>) {
    into.clear();
    let blue_first = matches!(format, Format::Xrgb8888 | Format::Argb8888);
    let opaque = matches!(format, Format::Xrgb8888 | Format::Xbgr8888);
    for [red, green, blue, alpha] in pixels.as_chunks::<4>().0 {
        let dark = |color: u8| (u16::from(color) * u16::from(*alpha) / 255) as u8;
        let (red, green, blue) = (dark(*red), dark(*green), dark(*blue));
        let alpha = if opaque { 255 } else { *alpha };
        into.extend(match blue_first {
            true => [blue, green, red, alpha],
            false => [red, green, blue, alpha],
        });
    }
}

/// Copies a picture into the memory that the program has shared.
fn copy(picture: &Picture, frame: &Frame) -> Result<(), CaptureFailureReason> {
    let width = picture.width as usize * 4;
    with_buffer_contents_mut(&frame.buffer(), |start, length, data| {
        let (Ok(offset), Ok(stride)) = (usize::try_from(data.offset), usize::try_from(data.stride))
        else {
            return Err(CaptureFailureReason::BufferConstraints);
        };
        let height = picture.height as usize;
        let end = stride
            .checked_mul(height.saturating_sub(1))
            .and_then(|size| size.checked_add(offset)?.checked_add(width));
        if height == 0 || stride < width || end.is_none_or(|end| end > length) {
            return Err(CaptureFailureReason::BufferConstraints);
        }
        let mut line = Vec::with_capacity(width);
        for (index, pixels) in picture.pixels.chunks_exact(width).enumerate() {
            row(pixels, data.format, &mut line);
            // SAFETY: Smithay keeps the memory mapped for as long as this runs. The last row ends before `length`, as checked
            // above, and no reference to the memory is made, because the program can write to it as well.
            unsafe {
                start
                    .add(offset + index * stride)
                    .copy_from_nonoverlapping(line.as_ptr(), width);
            }
        }
        Ok(())
    })
    .map_err(|_| CaptureFailureReason::BufferConstraints)?
}

/// The list of windows.
impl State {
    /// Whether the owner is asked something in it. Such a window can't be picked, and freezes what is shared.
    pub(crate) fn is_question(&self, item: &Item) -> bool {
        match item {
            Item::Layer { layer, .. } => layer.namespace() == QUESTION || is_ask(layer),
            Item::Window(shown) => self.is_question_window(shown.id),
            Item::Cover { .. } | Item::Dragged { .. } => false,
        }
    }

    fn is_question_window(&self, id: WindowId) -> bool {
        self.windows
            .info(id)
            .is_some_and(|info| &*info.app == QUESTION)
            && self
                .windows
                .surface(id)
                .and_then(|surface| surface.client())
                .is_some_and(|client| is_part(&client))
    }

    pub(super) fn list_window(&mut self, id: WindowId) {
        let Some(info) = self.windows.info(id) else {
            return;
        };
        if self.is_question_window(id) {
            return;
        }
        let capture = &mut self.thirdparty.capture;
        if let Some((_, handle)) = capture.listed.iter().find(|(other, _)| *other == id) {
            if handle.title() != *info.title || handle.app_id() != *info.app {
                handle.send_title(&info.title);
                handle.send_app_id(&info.app);
                handle.send_done();
            }
            return;
        }
        let handle = capture.list.new_toplevel_with_identifier::<State>(
            &*info.title,
            &*info.app,
            identifier(id),
        );
        handle.user_data().insert_if_missing_threadsafe(|| id);
        capture.listed.push((id, handle));
    }

    pub(super) fn unlist_window(&mut self, id: WindowId) {
        let capture = &mut self.thirdparty.capture;
        if let Some(index) = capture.listed.iter().position(|(other, _)| *other == id) {
            let (_, handle) = capture.listed.remove(index);
            capture.list.remove_toplevel(&handle);
        }
        // Dropping a session tells the other side that it is over.
        capture.shares.retain(|share| {
            !matches!(target(&share.session.source()), Some(Target::Window(other)) if other == id)
        });
    }
}

/// Pictures.
impl State {
    /// `None` while there is nothing to show, because the window is minimized or the display is gone.
    fn view_of(&self, target: &Target, cursor: bool) -> Option<View> {
        match target {
            Target::Display(output) => Some(View {
                local: false,
                cursor,
                ..View::of(self.displays.named(&output.name())?)
            }),
            Target::Window(id) => {
                let content = self.window_content(*id)?;
                let over_it = || {
                    let at = self.seat.pointer_location();
                    matches!(self.under(at), Under::Surface { of: Owner::Window(window), .. } if window == *id)
                };
                Some(View {
                    only: Some(*id),
                    cursor: cursor && over_it(),
                    ..self.view_of_area(content, false)
                })
            }
        }
    }

    /// Whether there may be a new picture of it right now.
    fn may_show(&self, target: &Target) -> bool {
        if self.is_covered() {
            return false;
        }
        match target {
            Target::Display(output) => {
                let area = crate::displays::geometry(output);
                !self
                    .items()
                    .iter()
                    .any(|item| self.is_question(item) && item.may_touch(area))
            }
            Target::Window(id) => self.windows.info(*id).is_some_and(|info| info.visible),
        }
    }

    /// Which pictures a window is made of. It looks the same as long as this is the same.
    fn looks(&self, id: WindowId) -> Vec<(ObjectId, CommitCounter)> {
        let mut surfaces = Vec::new();
        for item in self.items() {
            if !matches!(&item, Item::Window(shown) if shown.id == id) {
                continue;
            }
            let popups = item.popups();
            let popups = popups.iter().map(|(popup, _)| popup.wl_surface().clone());
            for root in popups.chain(item.root().map(|(root, _)| root)) {
                with_surfaces_surface_tree(&root, |surface, _| surfaces.push(surface.clone()));
            }
        }
        // Afterwards, because a surface is locked while its tree is walked.
        surfaces
            .iter()
            .filter_map(|surface| {
                let commit = with_renderer_surface_state(surface, |state| state.current_commit())?;
                Some((surface.id(), commit))
            })
            .collect()
    }

    /// A display has a new picture, and so have the shares that show it.
    pub(super) fn share_display(&mut self, display: &str) {
        if self.thirdparty.capture.shares.is_empty() {
            return;
        }
        let mut shares = std::mem::take(&mut self.thirdparty.capture.shares);
        for share in &mut shares {
            match target(&share.session.source()) {
                Some(Target::Display(output)) => share.fresh |= output.name() == display,
                // A pointer that moves over it counts as well.
                Some(Target::Window(id)) => {
                    share.fresh |= share.session.draw_cursor() || self.looks(id) != share.seen;
                }
                None => {}
            }
            self.answer(share);
        }
        self.keep_shares(shares);
    }

    /// Windows and displays have changed. Sizes may be different, and what was on hold can go on.
    pub(super) fn review_shares(&mut self) {
        if self.thirdparty.capture.shares.is_empty() {
            return;
        }
        if self.is_covered() {
            // Nobody sees what happens after the owner has left. Unlocking doesn't bring it back.
            self.thirdparty.capture.shares.clear();
            return;
        }
        let mut shares = std::mem::take(&mut self.thirdparty.capture.shares);
        shares.retain_mut(|share| {
            let Some(target) = target(&share.session.source()) else {
                return false;
            };
            let Some(view) = self.view_of(&target, false) else {
                return false;
            };
            let known = share.session.current_constraints();
            if known.is_none_or(|known| known.size != size(&view)) {
                share.session.update_constraints(constraints(&view));
                share.fresh = true;
            }
            self.answer(share);
            true
        });
        self.keep_shares(shares);
    }

    /// Whether somebody sees a window or a display at the moment.
    pub(crate) fn is_shared(&self) -> bool {
        !self.thirdparty.capture.shares.is_empty()
    }

    /// Puts them back, together with those that began meanwhile.
    fn keep_shares(&mut self, mut shares: Vec<Share>) {
        shares.append(&mut self.thirdparty.capture.shares);
        self.thirdparty.capture.shares = shares;
    }

    /// Sends a picture if one is wanted, there is something new and it may be seen.
    fn answer(&mut self, share: &mut Share) {
        if !share.fresh || share.waiting.is_none() {
            return;
        }
        let Some(target) = target(&share.session.source()) else {
            return;
        };
        if !self.may_show(&target) {
            return;
        }
        let Some(view) = self.view_of(&target, share.session.draw_cursor()) else {
            return;
        };
        let picture = match self.picture(&view) {
            Ok(picture) => picture,
            // It comes with the next drawing.
            Err(PictureError::Busy | PictureError::Covered) => return,
            Err(error) => {
                tracing::warn!("A shared screen has no picture: {error}");
                if let Some(frame) = share.waiting.take() {
                    frame.fail(CaptureFailureReason::Unknown);
                }
                return;
            }
        };
        let Some(frame) = share.waiting.take() else {
            return;
        };
        let known = share.session.current_constraints();
        let (width, height) = (picture.width as i32, picture.height as i32);
        if known.is_none_or(|known| known.size != (width, height).into()) {
            // The size has changed since the program made room for it. It hears the new one and tries again.
            return frame.fail(CaptureFailureReason::BufferConstraints);
        }
        match copy(&picture, &frame) {
            Ok(()) => {
                share.fresh = false;
                if let Target::Window(id) = target {
                    share.seen = self.looks(id);
                }
                frame.success(Transform::Normal, None, Duration::from(self.clock.now()));
            }
            Err(reason) => frame.fail(reason),
        }
    }
}

impl ForeignToplevelListHandler for State {
    fn foreign_toplevel_list_state(&mut self) -> &mut ForeignToplevelListState {
        &mut self.thirdparty.capture.list
    }
}

impl ImageCaptureSourceHandler for State {}

impl OutputCaptureSourceHandler for State {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState {
        &mut self.thirdparty.capture.outputs
    }

    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing(|| output.downgrade());
    }
}

impl ToplevelCaptureSourceHandler for State {
    fn toplevel_capture_source_state(&mut self) -> &mut ToplevelCaptureSourceState {
        &mut self.thirdparty.capture.windows
    }

    fn toplevel_source_created(
        &mut self,
        source: ImageCaptureSource,
        window: ForeignToplevelHandle,
    ) {
        if let Some(id) = window.user_data().get::<WindowId>() {
            source.user_data().insert_if_missing(|| *id);
        }
    }
}

impl ImageCopyCaptureHandler for State {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState {
        &mut self.thirdparty.capture.copies
    }

    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> {
        let view = self.view_of(&target(source)?, false)?;
        Some(constraints(&view))
    }

    fn new_session(&mut self, session: Session) {
        if self.is_covered() {
            // Dropping it tells the other side that it is over.
            return;
        }
        self.thirdparty.capture.shares.push(Share {
            session,
            waiting: None,
            fresh: true,
            seen: Vec::new(),
        });
    }

    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        let shares = &mut self.thirdparty.capture.shares;
        let Some(index) = shares.iter().position(|share| share.session == *session) else {
            return frame.fail(CaptureFailureReason::Stopped);
        };
        let mut share = shares.remove(index);
        share.waiting = Some(frame);
        self.answer(&mut share);
        self.thirdparty.capture.shares.push(share);
    }

    fn frame_aborted(&mut self, frame: smithay::wayland::image_copy_capture::FrameRef) {
        for share in &mut self.thirdparty.capture.shares {
            share.waiting.take_if(|waiting| **waiting == frame);
        }
    }

    fn session_destroyed(&mut self, session: SessionRef) {
        let capture = &mut self.thirdparty.capture;
        capture.shares.retain(|share| share.session != session);
        capture.copies.cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_are_in_the_order_the_program_asked_for() {
        let pixels = [200, 100, 0, 255, 200, 100, 0, 0];
        let mut line = Vec::new();
        row(&pixels, Format::Xrgb8888, &mut line);
        assert_eq!(line, [0, 100, 200, 255, 0, 0, 0, 255], "nothing is black");
        row(&pixels, Format::Abgr8888, &mut line);
        assert_eq!(line, [200, 100, 0, 255, 0, 0, 0, 0]);
    }
}
