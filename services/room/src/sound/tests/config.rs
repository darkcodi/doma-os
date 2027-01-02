//! Synthetic sources shared by the private PipeWire tests and the managed guest.
use std::{fs, io, path::Path};

pub fn pipewire(camera: bool) -> String {
    let modules = [
        "protocol-native",
        "metadata",
        "spa-device-factory",
        "spa-node-factory",
        "client-node",
        "client-device",
        "access",
        "adapter",
        "link-factory",
        "session-manager",
    ];
    let modules = modules.map(|name| format!("{{ name = libpipewire-module-{name} }}"));
    let camera = if camera {
        "{ factory = spa-node-factory args = { factory.name = videotestsrc node.name = bars media.class = Video/Source device.id = 99 } }"
    } else {
        ""
    };
    format!(
        "context.properties = {{ core.daemon = true core.name = pipewire-0 support.dbus = false }}\n\
         context.spa-libs = {{ support.* = support/libspa-support audio.convert.* = audioconvert/libspa-audioconvert \
         audiotestsrc = audiotestsrc/libspa-audiotestsrc videotestsrc = videotestsrc/libspa-videotestsrc }}\n\
         context.modules = [ {} ]\n\
         context.objects = [\n\
         {{ factory = adapter args = {{ factory.name = support.null-audio-sink node.name = speaker media.class = Audio/Sink \
         audio.position = [ FL FR ] object.linger = true }} }}\n\
         {{ factory = adapter args = {{ factory.name = audiotestsrc node.name = tone priority.session = 1000 media.class = Audio/Source \
         audio.position = [ FL FR ] object.linger = true node.driver = true }} }}\n{camera}\n]\n",
        modules.join(" ")
    )
}

pub fn wireplumber(root: &Path, settings: &Path) -> io::Result<()> {
    let own = root.join("wireplumber/wireplumber.conf.d");
    fs::create_dir_all(&own)?;
    fs::copy(settings, root.join("wireplumber/wireplumber.conf"))?;
    let rooms = include_str!("../../../data/wireplumber.conf");
    fs::write(own.join("60-rooms.conf"), rooms)?;
    // Nothing of the computer that this runs on.
    let without = [
        "hardware.audio",
        "hardware.bluetooth",
        "hardware.video-capture",
        "support.logind",
        "support.portal-permissionstore",
        "support.reserve-device",
    ];
    let without = without.map(|name| format!("{name} = disabled")).join(" ");
    let text = format!("wireplumber.profiles = {{ main = {{ {without} }} }}\n");
    fs::write(own.join("70-test.conf"), text)?;
    Ok(())
}
