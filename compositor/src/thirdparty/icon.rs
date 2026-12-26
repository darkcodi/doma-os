//! `xdg_toplevel_icon_v1`: an icon that belongs to one window, such as the picture of a contact in a chat.

use smithay::{
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::XdgToplevel,
        wayland_server::{
            DisplayHandle, protocol::wl_shm::Format, protocol::wl_surface::WlSurface,
        },
    },
    wayland::{
        compositor::with_states,
        shm::with_buffer_contents,
        xdg_toplevel_icon::{
            ToplevelIconCachedState, XdgToplevelIconHandler, XdgToplevelIconManager,
        },
    },
};

use crate::{notice::Notice, picture::Picture, state::State, wm::WindowId};

/// The largest side of an icon that is still read. Nobody shows bigger ones.
const LARGEST: i32 = 512;

/// The icon an app gave a window.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Icon {
    /// In the icon theme. It wins over the pictures if the theme has it.
    pub name: Option<String>,
    /// Square, each with the scale it was drawn for, the smallest first.
    pub pictures: Vec<(Picture, i32)>,
}

#[derive(Debug)]
pub struct Icons {
    _manager: XdgToplevelIconManager,
}

impl Icons {
    pub(super) fn new(display: &DisplayHandle) -> Self {
        let mut manager = XdgToplevelIconManager::new::<State>(display);
        // What the taskbar and the titles show, at the usual scales.
        for size in [16, 20, 24, 32, 48] {
            manager.add_icon_size(size);
        }
        Icons { _manager: manager }
    }
}

/// Four bytes for each pixel, blue first and darkened by the opacity, as nearly every app draws.
fn read(bytes: &[u8], width: i32, height: i32, stride: i32, opaque: bool) -> Option<Picture> {
    let (width, height, stride) = (
        usize::try_from(width).ok()?,
        usize::try_from(height).ok()?,
        usize::try_from(stride).ok()?,
    );
    let mut pixels = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let row = bytes.get(row * stride..)?.get(..width * 4)?;
        for [blue, green, red, alpha] in row.as_chunks::<4>().0 {
            let alpha = if opaque { 255 } else { *alpha };
            let bright = |color: u8| match alpha {
                0 => 0,
                255 => color,
                _ => (u32::from(color) * 255 / u32::from(alpha)).min(255) as u8,
            };
            pixels.extend([bright(*red), bright(*green), bright(*blue), alpha]);
        }
    }
    Some(Picture {
        width: width as u32,
        height: height as u32,
        pixels,
    })
}

impl State {
    /// The icon this window was given. `None` for nearly all of them: their icon is the one of the app.
    pub fn window_icon(&self, id: WindowId) -> Option<Icon> {
        let surface = self.windows.surface(id)?;
        let (name, buffers) = with_states(&surface, |states| {
            let mut state = states.cached_state.get::<ToplevelIconCachedState>();
            let state = state.current();
            let name = state.icon_name().map(str::to_owned);
            (name, state.buffers().to_vec())
        });
        let mut pictures: Vec<(Picture, i32)> = buffers
            .iter()
            .filter_map(|(buffer, scale)| {
                let picture = with_buffer_contents(buffer, |start, length, data| {
                    let offset = usize::try_from(data.offset).ok()?;
                    let size = usize::try_from(data.stride.checked_mul(data.height)?).ok()?;
                    let opaque = match data.format {
                        Format::Argb8888 => false,
                        Format::Xrgb8888 => true,
                        _ => return None,
                    };
                    if data.width > LARGEST || offset.checked_add(size)? > length {
                        return None;
                    }
                    // The app can change this memory at any time, so it is copied without a reference to it.
                    let mut bytes = vec![0; size];
                    // SAFETY: Smithay keeps the memory mapped for as long as this runs, and the range was checked just now.
                    unsafe {
                        start
                            .add(offset)
                            .copy_to_nonoverlapping(bytes.as_mut_ptr(), size)
                    };
                    read(&bytes, data.width, data.height, data.stride, opaque)
                });
                Some((picture.ok()??, *scale))
            })
            .collect();
        pictures.sort_by_key(|(picture, _)| picture.width);
        (name.is_some() || !pictures.is_empty()).then_some(Icon { name, pictures })
    }
}

impl XdgToplevelIconHandler for State {
    fn set_icon(&mut self, _: XdgToplevel, surface: WlSurface) {
        // It counts from the next commit on, which follows right away and before anybody hears this.
        if let Some(window) = self.windows.of_surface(&surface) {
            self.tell(Notice::WindowChanged(window));
            self.after_turn
                .push(Box::new(move |state| state.dress_icon(window)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_come_out_as_the_app_meant_them() {
        // Half transparent red, with two bytes of nothing at the end of each row.
        let bytes = [0, 0, 128, 128, 9, 9, 10, 20, 30, 255, 9, 9];
        let picture = read(&bytes, 1, 2, 6, false).unwrap();
        assert_eq!(picture.pixel(0, 0), Some([255, 0, 0, 128]));
        assert_eq!(picture.pixel(0, 1), Some([30, 20, 10, 255]));
        let opaque = read(&bytes, 1, 2, 6, true).unwrap();
        assert_eq!(opaque.pixel(0, 0), Some([128, 0, 0, 255]));
        assert_eq!(read(&bytes, 1, 3, 6, false), None, "too short");
        assert_eq!(read(&bytes, -1, 1, 6, false), None);
    }
}
