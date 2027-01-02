//! Native capture using the same PipeWire stream API as a desktop app.
//! Both test sources are produced by the private PipeWire daemon.
use anyhow::{Context, Result, ensure};
use pipewire::{
    context::ContextRc,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{
        param::{
            ParamType,
            audio::{AudioFormat, AudioInfoRaw},
            format::{FormatProperties, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{Object, Pod, Value, object, property, serialize::PodSerializer},
        utils::{Direction, SpaTypes},
    },
    stream::{StreamBox, StreamFlags, StreamState},
};
use std::{cell::Cell, io::Cursor, os::fd::OwnedFd, rc::Rc};

fn offer(video: bool) -> Result<Vec<u8>> {
    let object = if video {
        object!(
            SpaTypes::ObjectParamFormat,
            ParamType::EnumFormat,
            property!(FormatProperties::MediaType, Id, MediaType::Video),
            property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
            property!(FormatProperties::VideoFormat, Id, VideoFormat::RGB),
        )
    } else {
        let mut audio = AudioInfoRaw::new();
        audio.set_format(AudioFormat::F32LE);
        audio.set_channels(2);
        audio.set_rate(48000);
        Object {
            type_: SpaTypes::ObjectParamFormat.as_raw(),
            id: ParamType::EnumFormat.as_raw(),
            properties: audio.into(),
        }
    };
    let (data, _) = PodSerializer::serialize(Cursor::new(Vec::new()), &Value::Object(object))?;
    Ok(data.into_inner())
}

pub fn check(socket: OwnedFd, source: &str, ready: impl FnOnce() -> Result<()>) -> Result<()> {
    let video = source == "bars";
    ensure!(video || source == "tone");
    let main = MainLoopRc::new(None).context("Start capture loop")?;
    let context = ContextRc::new(&main, None).context("Open PipeWire context")?;
    let core = context
        .connect_fd_rc(socket, None)
        .context("Use capture socket")?;
    let kind = if video { "Video" } else { "Audio" };
    let settings = properties! {
        "media.type" => kind,
        "media.category" => "Capture",
        "media.role" => "Communication",
        "target.object" => source,
    };
    let stream = StreamBox::new(&core, "recording", settings)?;
    let done = Rc::new(Cell::new(false));
    let _listener = stream
        .add_local_listener_with_user_data((0usize, 0usize))
        .state_changed({
            let main = main.clone();
            move |_, _, _, now| {
                if matches!(now, StreamState::Error(_)) {
                    main.quit();
                }
            }
        })
        .param_changed(move |_, shape, id, param| {
            if video && id == ParamType::Format.as_raw() {
                let mut info = VideoInfoRaw::new();
                if param.is_some_and(|p| info.parse(p).is_ok()) {
                    *shape = (info.size().width as usize, info.size().height as usize);
                }
            }
        })
        .process({
            let main = main.clone();
            let done = done.clone();
            move |stream, shape| {
                while let Some(mut buffer) = stream.dequeue_buffer() {
                    let Some(block) = buffer.datas_mut().first_mut() else {
                        continue;
                    };
                    let chunk = block.chunk();
                    let (start, len, stride) = (
                        chunk.offset() as usize,
                        chunk.size() as usize,
                        chunk.stride() as usize,
                    );
                    let Some(data) = block
                        .data()
                        .and_then(|bytes| bytes.get(start..start.saturating_add(len)))
                    else {
                        continue;
                    };
                    if len == 0 {
                        continue;
                    }
                    let valid = if video {
                        let (w, h) = *shape;
                        w > 0
                            && h > 0
                            && stride >= w.saturating_mul(3)
                            && len == stride.saturating_mul(h)
                            && data[..w * 3].windows(2).any(|x| x[0] != x[1])
                    } else {
                        len >= 256
                            && len % 8 == 0
                            && data.chunks_exact(4).any(|sample| {
                                let n = f32::from_le_bytes(sample.try_into().unwrap());
                                n.is_finite() && (0.001..=1.0).contains(&n.abs())
                            })
                    };
                    if valid && !done.replace(true) {
                        main.quit();
                        break;
                    }
                }
            }
        })
        .register()?;
    let bytes = offer(video)?;
    stream.connect(
        Direction::Input,
        None,
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut [Pod::from_bytes(&bytes).context("Invalid stream format")?],
    )?;
    #[cfg(test)]
    let timer = main.loop_().add_timer({
        let main = main.clone();
        move |_| main.quit()
    });
    #[cfg(test)]
    timer
        .update_timer(Some(std::time::Duration::from_secs(3)), None)
        .into_result()?;
    main.run();
    ensure!(done.get(), "Missing {source} data");
    ready()?;
    // The worker keeps processing buffers while the broker withdraws the
    // grant. A voluntary exit cannot satisfy the revocation check.
    #[cfg(not(test))]
    {
        main.run();
        anyhow::bail!("The stream ended before revocation.")
    }
    #[cfg(test)]
    Ok(())
}
