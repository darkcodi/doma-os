//! No display goes dark between two programs: the screen for the passphrase, the greeter, the session, and the screen for going
//! down each take over the picture of the one before.
//!
//! | Who | What it does |
//! | --- | --- |
//! | The one that goes | [`leave`]: closes its last picture instead of erasing it, so the kernel goes on showing it |
//! | The one that comes | [`shown`]: finds out which display hangs on which pipe, and leaves that alone until its own first picture is there |
//!
//! Turning a laptop's own panel off and on again takes up to a second, and that would be black. Two things outside of here have
//! to help (`nix/modules/splash.nix`): nobody may draw a console on the display in between, and the card has to stay open.

use std::{io, os::fd::AsFd};

use smithay::reexports::{
    drm::control::{Device, Mode, PlaneType, connector, crtc, framebuffer, plane, property},
    rustix::{self, ioctl},
};

/// Closes a picture and leaves it on the display (`DRM_IOCTL_MODE_CLOSEFB`). Without that, the kernel turns a display off when
/// the program goes whose picture it shows. Linux has it since 6.8.
#[repr(C)]
struct Close {
    picture: u32,
    padding: u32,
}

const CLOSE: ioctl::Opcode = ioctl::opcode::read_write::<Close>(b'd', 0xd0);

fn close(device: &impl AsFd, picture: framebuffer::Handle) -> io::Result<()> {
    let mut close = Close {
        picture: picture.into(),
        padding: 0,
    };
    // SAFETY: the kernel reads these eight bytes, and `Close` is laid out as `struct drm_mode_closefb`.
    unsafe { ioctl::ioctl(device, ioctl::Updater::<CLOSE, _>::new(&mut close)) }
        .map_err(|error: rustix::io::Errno| error.into())
}

/// The displays that are on, and the pipe that each of them hangs on. Nothing is asked of the displays themselves.
pub fn shown(device: &impl Device) -> Vec<(connector::Handle, crtc::Handle)> {
    let Ok(resources) = device.resource_handles() else {
        return Vec::new();
    };
    let pipe = |connector: connector::Handle| {
        let encoder = device.get_connector(connector, false).ok()?;
        let pipe = device
            .get_encoder(encoder.current_encoder()?)
            .ok()?
            .crtc()?;
        device.get_crtc(pipe).ok()?.mode()?;
        Some((connector, pipe))
    };
    let connectors = resources.connectors().iter();
    connectors.filter_map(|one| pipe(*one)).collect()
}

/// Whether a pipe is in this mode already. Its name and where it is from don't count.
pub fn has_mode(device: &impl Device, pipe: crtc::Handle, mode: &Mode) -> bool {
    let what = |mode: &Mode| {
        let (size, clock, flags) = (mode.size(), mode.clock(), mode.flags());
        (size, clock, flags, mode.hsync(), mode.vsync(), mode.vscan())
    };
    let now = device.get_crtc(pipe).ok().and_then(|info| info.mode());
    now.is_some_and(|now| what(&now) == what(mode))
}

/// A layer of the graphics card with something on it.
struct Used {
    plane: plane::Handle,
    pipe: crtc::Handle,
    content: framebuffer::Handle,
    /// It is the picture itself. Pointers and the like are on others.
    is_picture: bool,
}

fn used(device: &impl Device) -> io::Result<Vec<Used>> {
    let mut found = Vec::new();
    for handle in device.plane_handles()? {
        let plane = device.get_plane(handle)?;
        if let (Some(pipe), Some(content)) = (plane.crtc(), plane.framebuffer()) {
            found.push(Used {
                plane: handle,
                pipe,
                content,
                is_picture: kind(device, handle)? == PlaneType::Primary as property::RawValue,
            });
        }
    }
    Ok(found)
}

fn kind(device: &impl Device, plane: plane::Handle) -> io::Result<property::RawValue> {
    for (property, value) in device.get_properties(plane)? {
        if device.get_property(property)?.name().to_str() == Ok("type") {
            return Ok(value);
        }
    }
    Err(io::Error::other("a plane doesn't say what it is for"))
}

/// Takes away what lies on top of the pictures: the pointer of whoever was here before, or the own one before leaving.
pub fn only_pictures(device: &impl Device) -> io::Result<()> {
    for used in used(device)?.iter().filter(|used| !used.is_picture) {
        // Without a content, the places don't count.
        device.set_plane(used.plane, used.pipe, None, 0, (0, 0, 0, 0), (0, 0, 0, 0))?;
    }
    Ok(())
}

/// The last pictures stay on the displays when this program ends, until the next one has its own.
pub fn leave(device: &(impl Device + AsFd)) {
    let done = only_pictures(device).and_then(|()| {
        used(device)?
            .iter()
            .try_for_each(|used| close(device, used.content))
    });
    if let Err(error) = done {
        tracing::info!("The displays go dark until the next picture: {error}");
    }
}
