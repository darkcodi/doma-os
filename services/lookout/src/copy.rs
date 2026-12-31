//! Puts text on the clipboard, for a button of a balloon. There is no window, so it takes the way for parts of the desktop, which only
//! the socket for those has: `socket = "shell"` in `services/session-manager/session.toml`.

use std::io::Write;
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1},
    ext_data_control_manager_v1::ExtDataControlManagerV1,
    ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self as source, ExtDataControlSourceV1},
};

/// The names that apps ask for text by.
const TEXTS: [&str; 4] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
];

/// Whoever pastes gets the text from this program, so it stays until something else is copied. It sleeps meanwhile.
pub fn copy(text: String) -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) =
        registry_queue_init::<Holder>(&connection).map_err(|e| e.to_string())?;
    let handle = queue.handle();
    let manager: ExtDataControlManagerV1 = globals
        .bind(&handle, 1..=1, ())
        .map_err(|e| e.to_string())?;
    let seat: wl_seat::WlSeat = globals
        .bind(&handle, 1..=1, ())
        .map_err(|e| e.to_string())?;
    let device = manager.get_data_device(&seat, &handle, ());
    let source = manager.create_data_source(&handle, ());
    for name in TEXTS {
        source.offer(name.into());
    }
    device.set_selection(Some(&source));
    let mut holder = Holder { text, over: false };
    while !holder.over {
        queue
            .blocking_dispatch(&mut holder)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

struct Holder {
    text: String,
    over: bool,
}

impl Dispatch<ExtDataControlSourceV1, ()> for Holder {
    fn event(
        holder: &mut Self,
        _: &ExtDataControlSourceV1,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            source::Event::Send { fd, .. } => {
                let text = holder.text.clone();
                // An app that doesn't read holds up nobody else.
                std::thread::spawn(move || std::fs::File::from(fd).write_all(text.as_bytes()));
            }
            source::Event::Cancelled => holder.over = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for Holder {
    fn event(
        holder: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            // What others copy is none of its business.
            device::Event::DataOffer { id } => id.destroy(),
            device::Event::Finished => holder.over = true,
            _ => {}
        }
    }

    wayland_client::event_created_child!(Holder, ExtDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Holder {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Holder: ignore wl_seat::WlSeat);
delegate_noop!(Holder: ignore ExtDataControlManagerV1);
delegate_noop!(Holder: ignore ExtDataControlOfferV1);
