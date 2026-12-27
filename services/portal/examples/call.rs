//! `call FILE`: an app for calls, as far as sharing goes. It asks xdg-desktop-portal for a window and watches it until that is
//! over. What it sees goes into a file, one line of JSON each: `["sees", width, height, checksum]` for each picture that is
//! another one than the last, and `["ended"]`. For `nix/tests/third-party.nix`.

use futures_util::StreamExt;
use pipewire::{
    context::ContextRc,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{
        param::{
            ParamType,
            format::{FormatProperties, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{Pod, Value, object, property, serialize::PodSerializer},
        utils::{Direction, SpaTypes},
    },
    stream::{StreamBox, StreamFlags},
};
use serde_json::json;
use std::{
    collections::HashMap,
    error::Error,
    fs::{File, OpenOptions},
    io::Write,
    os::fd::OwnedFd,
    time::{Duration, Instant},
};
use zbus::{
    Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant, message::Type,
};

type Done<T> = Result<T, Box<dyn Error>>;
type Given<'a> = HashMap<&'a str, Variant<'a>>;
type Answer = HashMap<String, OwnedVariant>;

const WINDOWS: u32 = 2;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Done<()> {
    let path = std::env::args_os().nth(1).ok_or("call FILE")?;
    let mut said = OpenOptions::new().create(true).append(true).open(path)?;
    wait_for_a_name();
    let bus = Connection::session().await?;
    let mut answers = signals(&bus, "Request", "Response").await?;
    let mut ends = signals(&bus, "Session", "Closed").await?;

    let wish = Given::from([("session_handle_token", "call".into())]);
    let made = ask(&bus, &mut answers, "CreateSession", &(wish,)).await?;
    let session = OwnedObjectPath::try_from(read::<String>(&made, "session_handle")?)?;
    let wish = Given::from([("types", WINDOWS.into())]);
    ask(&bus, &mut answers, "SelectSources", &(&session, wish)).await?;
    let started = ask(&bus, &mut answers, "Start", &(&session, "", Given::new())).await?;
    let streams: Vec<(u32, Answer)> = read(&started, "streams")?;
    let node = streams.first().ok_or("nothing is shared")?.0;
    let line = call(&bus, "OpenPipeWireRemote", &(&session, Given::new())).await?;
    let line: zbus::OwnedFd = line.body().deserialize()?;

    let sees = said.try_clone()?;
    std::thread::spawn(move || {
        if let Err(error) = watch(line.into(), node, sees) {
            eprintln!("The window can't be seen: {error}");
            std::process::exit(1);
        }
    });
    ends.next().await.ok_or("the bus is gone")??;
    writeln!(said, "{}", json!(["ended"]))?;
    Ok(())
}

/// The portal knows an app by its scope, and Doma makes that a moment after the app has begun. Larger apps take longer than that
/// until they ask for something, and this one would come too early.
fn wait_for_a_name() {
    let begin = Instant::now();
    let named = || {
        let group = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        group.contains("/app-doma-")
    };
    while !named() && begin.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(10));
    }
}

async fn signals(bus: &Connection, interface: &str, name: &str) -> Done<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(format!("org.freedesktop.portal.{interface}"))
        .member(name.to_owned())
        .build()?;
    Ok(MessageStream::for_match_rule(rule, bus, None).await?)
}

async fn call<B>(bus: &Connection, method: &str, body: &B) -> zbus::Result<zbus::Message>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    bus.call_method(
        Some("org.freedesktop.portal.Desktop"),
        "/org/freedesktop/portal/desktop",
        Some("org.freedesktop.portal.ScreenCast"),
        method,
        body,
    )
    .await
}

/// For methods that answer later, with a signal. One at a time, so the next signal is the answer.
async fn ask<B>(
    bus: &Connection,
    answers: &mut MessageStream,
    method: &str,
    body: &B,
) -> Done<Answer>
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    call(bus, method, body).await?;
    let answer = answers.next().await.ok_or("the bus is gone")??;
    let (result, answer): (u32, Answer) = answer.body().deserialize()?;
    match result {
        0 => Ok(answer),
        _ => Err(format!("{method} ended with {result}").into()),
    }
}

fn read<T: TryFrom<OwnedVariant>>(answer: &Answer, key: &str) -> Done<T> {
    let value = answer.get(key).ok_or_else(|| format!("no {key}"))?;
    T::try_from(value.try_clone()?).map_err(|_| format!("{key} is of another kind").into())
}

/// Writes down every picture that is another one than the last.
fn watch(line: OwnedFd, node: u32, mut said: File) -> Done<()> {
    let main = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main, None)?;
    let core = context.connect_fd_rc(line, None)?;
    let about = properties! {
        "media.type" => "Video",
        "media.category" => "Capture",
        "media.role" => "Screen",
    };
    let stream = StreamBox::new(&core, "call", about)?;
    let _events = stream
        .add_local_listener_with_user_data((0_u32, 0_u32))
        .param_changed(|_, size, id, param| {
            let mut info = VideoInfoRaw::new();
            if let Some(param) = param.filter(|_| id == ParamType::Format.as_raw())
                && info.parse(param).is_ok()
            {
                *size = (info.size().width, info.size().height);
            }
        })
        .process({
            let mut last = None;
            move |stream, (width, height)| {
                while let Some(mut buffer) = stream.dequeue_buffer() {
                    let Some(data) = buffer.datas_mut().first_mut() else {
                        continue;
                    };
                    let size = data.chunk().size() as usize;
                    // An empty one is to be skipped.
                    let Some(picture) = data.data().map(|data| &data[..size.min(data.len())])
                    else {
                        continue;
                    };
                    let sum = |sum: u64, byte: &u8| (sum * 31 + u64::from(*byte)) % 1_000_003;
                    let now = picture.iter().fold(0, sum);
                    if size > 0 && last.replace((*width, *height, now)) != last {
                        let _ = writeln!(said, "{}", json!(["sees", *width, *height, now]));
                    }
                }
            }
        })
        .register()?;
    let format = object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(FormatProperties::VideoFormat, Id, VideoFormat::BGRx),
    );
    let format =
        PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(format))?;
    let format = format.0.into_inner();
    stream.connect(
        Direction::Input,
        Some(node),
        StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS,
        &mut [Pod::from_bytes(&format).ok_or("a broken format")?],
    )?;
    main.run();
    Ok(())
}
