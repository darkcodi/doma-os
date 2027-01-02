//! A shared display or window as a stream in PipeWire.
//!
//! Every stream has a thread of its own, with one loop for both connections. It sleeps while nobody watches, and also while
//! somebody watches a screen on which nothing changes. How many pictures a second there are is up to the display, and whoever
//! watches can ask for fewer.
//!
//! ```text
//! compositor ── only when something has changed ──► shared memory ──► a buffer of PipeWire ──► the app
//! ```

use std::{
    cell::RefCell,
    os::fd::{AsFd, AsRawFd},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

use pipewire::{
    channel,
    context::ContextRc,
    keys,
    loop_::Timeout,
    main_loop::MainLoopRc,
    properties::properties,
    spa::{
        self,
        param::{
            ParamType,
            format::{FormatProperties, MediaSubtype, MediaType},
            video::{VideoFormat, VideoInfoRaw},
        },
        pod::{
            ChoiceValue, Object, Pod, Property, Value, object, property, serialize::PodSerializer,
        },
        support::system::IoFlags,
        utils::{Choice, ChoiceEnum, ChoiceFlags, Direction, Fraction, Rectangle, SpaTypes},
    },
    stream::{Stream, StreamBox, StreamFlags, StreamState},
};
use tokio::sync::oneshot;

use crate::screen::{Display, Order, Screen, ScreenError};

/// Nobody needs more pictures a second.
const MOST: u32 = 240;

/// How long until a full stream is tried again, at first and at most.
const RETRY: (Duration, Duration) = (Duration::from_millis(8), Duration::from_millis(500));

/// After a picture that couldn't be drawn.
const PAUSE: Duration = Duration::from_millis(500);

#[derive(Debug, thiserror::Error)]
pub enum CastError {
    #[error(transparent)]
    Screen(#[from] ScreenError),
    #[error("PipeWire doesn't take the stream: {0}. Check that the service pipewire runs.")]
    PipeWire(String),
}

fn pipewire(error: impl std::fmt::Display) -> CastError {
    CastError::PipeWire(error.to_string())
}

/// Where the two servers are, and where screenshots go. `None` is the usual place.
#[derive(Debug, Clone, Default)]
pub struct Places {
    pub desktop: Option<PathBuf>,
    pub pipewire: Option<PathBuf>,
    pub pictures: Option<PathBuf>,
}

impl Places {
    /// A new connection to the compositor.
    pub fn screen(&self) -> Result<Screen, ScreenError> {
        match &self.desktop {
            Some(path) => Screen::connect_to(path),
            None => Screen::connect(),
        }
    }
}

/// What an app needs to find the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    /// The node in PipeWire. The number is used again once the stream is over.
    pub node: u32,
    /// Its serial number, which is never used again.
    pub serial: Option<u64>,
    /// In pixels.
    pub size: (u32, u32),
    /// The display that is shared, if it isn't a window.
    pub display: Option<Display>,
}

/// A running stream. Dropping it ends it.
pub struct Cast {
    send: channel::Sender<Action>,
}

enum Action {
    Allow,
    Stop,
}

impl Cast {
    pub(crate) fn allow(&self) {
        let _ = self.send.send(Action::Allow);
    }
}

impl std::fmt::Debug for Cast {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cast")
    }
}

impl Drop for Cast {
    fn drop(&mut self) {
        // The thread may have ended already.
        let _ = self.send.send(Action::Stop);
    }
}

/// Starts to share a source, and returns once an app can connect to it. `over` is called when it ends by itself, because the
/// window was closed or one of the servers is gone.
pub async fn start(
    places: Places,
    source: String,
    cursor: bool,
    over: impl FnOnce() + Send + 'static,
) -> Result<(Cast, Started), CastError> {
    let (cast, started) = prepare(places, source, cursor, over).await?;
    cast.allow();
    Ok((cast, started))
}

/// The node can negotiate with PipeWire, but no picture leaves until
/// the portal allows the whole selection. Cancellation drops the handle
/// even if the thread is still waiting for PipeWire to assign a node.
pub(crate) async fn prepare(
    places: Places,
    source: String,
    cursor: bool,
    over: impl FnOnce() + Send + 'static,
) -> Result<(Cast, Started), CastError> {
    let (send, commands) = channel::channel();
    let cast = Cast { send };
    let (tell, started) = oneshot::channel();
    std::thread::Builder::new()
        .name("cast".into())
        .spawn(move || {
            let tell = Rc::new(RefCell::new(Some(tell)));
            match run(&places, &source, cursor, commands, &tell) {
                Ok(End::Asked) => {}
                Ok(End::Over) => {
                    tracing::info!("{source} isn't shared any more, because it is gone");
                    over();
                }
                Err(error) => match tell.take() {
                    // Nobody has seen the stream yet, so this is the answer.
                    Some(tell) => drop(tell.send(Err(error))),
                    None => {
                        tracing::warn!("{source} isn't shared any more: {error}");
                        over();
                    }
                },
            }
        })
        .map_err(pipewire)?;
    let started = started
        .await
        .unwrap_or_else(|_| Err(CastError::PipeWire("the stream ended at once".into())))?;
    Ok((cast, started))
}

type Tell = Rc<RefCell<Option<oneshot::Sender<Result<Started, CastError>>>>>;

/// Why a stream has ended.
enum End {
    /// Somebody stopped it.
    Asked,
    /// There is nothing to share any more.
    Over,
}

/// What both sides have agreed on.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Agreed {
    order: Order,
    size: (u32, u32),
    /// Between two pictures.
    least: Duration,
}

/// What PipeWire has said since the last time. Its callbacks only write it down, because they can come in the middle of a
/// call.
#[derive(Debug, Default)]
struct News {
    allowed: bool,
    watched: bool,
    agreed: Option<Agreed>,
    failed: Option<String>,
    stop: bool,
}

fn run(
    places: &Places,
    source: &str,
    cursor: bool,
    commands: channel::Receiver<Action>,
    tell: &Tell,
) -> Result<End, CastError> {
    let mut screen = places.screen()?;
    let size = screen.share(source, cursor)?;
    let display = screen.display(source);

    let main = MainLoopRc::new(None).map_err(pipewire)?;
    let context = ContextRc::new(&main, None).map_err(pipewire)?;
    let remote = places.pipewire.as_ref().map(|path| {
        properties! { *keys::REMOTE_NAME => path.display().to_string() }
    });
    let core = context.connect_rc(remote).map_err(pipewire)?;
    let stream = StreamBox::new(
        &core,
        "doma-screen",
        properties! {
            *keys::MEDIA_CLASS => "Video/Source",
            *keys::MEDIA_ROLE => "Screen",
            *keys::NODE_NAME => "doma-screen",
            *keys::NODE_DESCRIPTION => "Shared screen",
        },
    )
    .map_err(pipewire)?;

    let news = Rc::new(RefCell::new(News::default()));
    let _commands = commands.attach(main.loop_(), {
        let news = news.clone();
        move |command| match command {
            Action::Allow => news.borrow_mut().allowed = true,
            Action::Stop => news.borrow_mut().stop = true,
        }
    });
    let _core = core
        .add_listener_local()
        .error({
            let news = news.clone();
            move |id, _, _, message| {
                // Only the connection itself. The stream reports its own errors.
                if id == pipewire::core::PW_ID_CORE {
                    news.borrow_mut().failed = Some(message.to_owned());
                }
            }
        })
        .register();
    let _events = stream
        .add_local_listener_with_user_data(news.clone())
        .state_changed(|_, news, _, now| {
            let mut news = news.borrow_mut();
            news.watched = now == StreamState::Streaming;
            if let StreamState::Error(error) = now {
                news.failed = Some(error);
            }
        })
        .param_changed(|stream, news, id, param| {
            if id != ParamType::Format.as_raw() {
                return;
            }
            let agreed = param.and_then(read_format);
            // This has to be said in here. A moment later, PipeWire may have made buffers of its own idea already, and no
            // picture fits into those.
            let told = agreed.map_or(Ok(()), |agreed| tell_buffers(stream, agreed.size));
            let mut news = news.borrow_mut();
            news.agreed = agreed;
            if let Err(error) = told {
                news.failed = Some(error.to_string());
            }
        })
        .register()
        .map_err(pipewire)?;

    let offer = write(format(size))?;
    stream
        .connect(
            Direction::Output,
            None,
            StreamFlags::DRIVER | StreamFlags::MAP_BUFFERS,
            &mut [pod(&offer)?],
        )
        .map_err(pipewire)?;

    // Only to be woken by it. What it has to say is read below.
    let desktop = screen.as_fd().try_clone_to_owned();
    let desktop = desktop.map_err(|error| ScreenError::Broken(error.to_string()))?;
    let _desktop = main.loop_().add_io(desktop, IoFlags::IN, |_| {});

    let mut work = Work {
        source,
        cursor,
        offered: size,
        agreed: None,
        watched: false,
        given: false,
        last: None,
        retry: RETRY.0,
    };
    loop {
        {
            let news = news.borrow();
            if news.stop {
                return Ok(End::Asked);
            }
            if let Some(failed) = &news.failed {
                return Err(pipewire(failed));
            }
        }
        if tell.borrow().is_some()
            && stream.state() == StreamState::Paused
            && let Some(tell) = tell.take()
        {
            let started = Started {
                node: stream.node_id(),
                serial: stream
                    .properties()
                    .get("object.serial")
                    .and_then(|serial| serial.parse().ok()),
                size,
                display: display.clone(),
            };
            if tell.send(Ok(started)).is_err() {
                // The app has given up meanwhile.
                return Ok(End::Asked);
            }
        }
        while screen.dispatch()? {}
        if screen.is_over() {
            return Ok(End::Over);
        }
        let (watched, agreed) = {
            let news = news.borrow();
            (news.allowed && news.watched, news.agreed)
        };
        let again = work.go_on(&mut screen, &stream, watched, agreed)?;
        let timeout = match again {
            // Whole milliseconds, rounded up, or it would wake up too early and do nothing.
            Some(again) => Timeout::Finite(
                again.saturating_duration_since(Instant::now()) + Duration::from_millis(1),
            ),
            None => Timeout::Infinite,
        };
        main.loop_().iterate(timeout);
    }
}

struct Work<'a> {
    source: &'a str,
    cursor: bool,
    /// The size in the offer to the app.
    offered: (u32, u32),
    agreed: Option<Agreed>,
    watched: bool,
    /// The app has the picture that arrived last.
    given: bool,
    /// When it got it.
    last: Option<Instant>,
    retry: Duration,
}

impl Work<'_> {
    /// Does everything that can be done right now. Returns when to try again if nothing happens until then.
    fn go_on(
        &mut self,
        screen: &mut Screen,
        stream: &Stream,
        watched: bool,
        agreed: Option<Agreed>,
    ) -> Result<Option<Instant>, CastError> {
        self.agreed = agreed;
        if watched != std::mem::replace(&mut self.watched, watched) && watched {
            // Whoever begins to watch gets a picture right away, also of a screen on which nothing happens.
            screen.share(self.source, self.cursor)?;
            self.given = false;
        }
        if let Some(size) = screen.size()
            && size != self.offered
        {
            self.offered = size;
            let offer = write(format(size))?;
            stream
                .update_params(&mut [pod(&offer)?])
                .map_err(pipewire)?;
        }
        let Some(agreed) = self
            .agreed
            .filter(|agreed| watched && agreed.size == self.offered)
        else {
            return Ok(None);
        };
        let now = Instant::now();
        match screen.arrived() {
            None => return Ok(None),
            Some(true) if !self.given => {
                if !give(screen, stream, agreed)? {
                    // The app is slower than the screen, and still has all of the buffers.
                    let again = now + self.retry;
                    self.retry = (self.retry * 2).min(RETRY.1);
                    return Ok(Some(again));
                }
                self.retry = RETRY.0;
                self.given = true;
                self.last = Some(now);
            }
            Some(true) => {}
            Some(false) => {
                // The first one of all, one with the wrong size, or one that failed. The last kind must not be tried in a loop.
                if self.last.is_some_and(|last| now < last + PAUSE) && !self.given {
                    return Ok(self.last.map(|last| last + PAUSE));
                }
                self.last = Some(now);
                self.given = false;
                screen.ask(agreed.order)?;
                return Ok(None);
            }
        }
        if let Some(next) = self.last.map(|last| last + agreed.least)
            && next > now
        {
            return Ok(Some(next));
        }
        self.given = false;
        screen.ask(agreed.order)?;
        Ok(None)
    }
}

/// Says what the memory for the pictures has to be like.
fn tell_buffers(stream: &Stream, size: (u32, u32)) -> Result<(), CastError> {
    let buffers = write(buffers(size))?;
    stream
        .update_params(&mut [pod(&buffers)?])
        .map_err(pipewire)
}

/// Puts a picture into the stream. Returns whether there was a place for it.
fn give(screen: &Screen, stream: &Stream, agreed: Agreed) -> Result<bool, CastError> {
    // Goes on its way when it is dropped.
    let Some(mut buffer) = stream.dequeue_buffer() else {
        return Ok(false);
    };
    let Some(data) = buffer.datas_mut().first_mut() else {
        return Ok(true);
    };
    let stride = agreed.size.0 as usize * 4;
    let copied = match data.data() {
        Some(memory) => screen.copy(memory, stride),
        None => Err(ScreenError::Broken(
            "PipeWire has no memory for a picture".into(),
        )),
    };
    // An empty chunk tells the app to skip this one.
    let size = match copied {
        Ok(size) if size == agreed.size => stride as u32 * size.1,
        Ok(_) => 0,
        Err(error) => {
            tracing::debug!("A picture was left out: {error}");
            0
        }
    };
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = stride as i32;
    *chunk.size_mut() = size;
    Ok(true)
}

fn read_format(param: &Pod) -> Option<Agreed> {
    let mut info = VideoInfoRaw::new();
    info.parse(param).ok()?;
    let order = match info.format() {
        VideoFormat::BGRx => Order::Bgrx,
        VideoFormat::BGRA => Order::Bgra,
        VideoFormat::RGBx => Order::Rgbx,
        VideoFormat::RGBA => Order::Rgba,
        _ => return None,
    };
    let size = info.size();
    let most = info.max_framerate();
    let least = if most.num == 0 {
        Duration::ZERO
    } else {
        // A little less, so that 60 a second on a display with 60 a second doesn't leave out every other one.
        Duration::from_secs_f64(f64::from(most.denom.max(1)) / f64::from(most.num) * 0.9)
    };
    Some(Agreed {
        order,
        size: (size.width, size.height),
        least: least.min(Duration::from_secs(10)),
    })
}

/// What the stream offers: this size, any of four orders of bytes, and as many pictures as there are.
fn format((width, height): (u32, u32)) -> Object {
    let size = Rectangle { width, height };
    object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        property!(FormatProperties::MediaType, Id, MediaType::Video),
        property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRx,
            VideoFormat::BGRx,
            VideoFormat::BGRA,
            VideoFormat::RGBx,
            VideoFormat::RGBA
        ),
        property!(FormatProperties::VideoSize, Rectangle, size),
        // Not a fixed number: a new picture comes when there is one.
        property!(
            FormatProperties::VideoFramerate,
            Fraction,
            Fraction { num: 0, denom: 1 }
        ),
        property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction { num: 60, denom: 1 },
            Fraction { num: 1, denom: 1 },
            Fraction {
                num: MOST,
                denom: 1
            }
        ),
    )
}

fn buffers((width, height): (u32, u32)) -> Object {
    use spa::sys;
    let number = |value: u32| Value::Int(i32::try_from(value).unwrap_or(i32::MAX));
    let stride = width.saturating_mul(4);
    let kinds = 1 << sys::SPA_DATA_MemFd | 1 << sys::SPA_DATA_MemPtr;
    let choice = |choice| Value::Choice(ChoiceValue::Int(Choice(ChoiceFlags::empty(), choice)));
    Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(
                sys::SPA_PARAM_BUFFERS_buffers,
                choice(ChoiceEnum::Range {
                    default: 3,
                    min: 2,
                    max: 8,
                }),
            ),
            Property::new(sys::SPA_PARAM_BUFFERS_blocks, Value::Int(1)),
            Property::new(
                sys::SPA_PARAM_BUFFERS_size,
                number(stride.saturating_mul(height)),
            ),
            Property::new(sys::SPA_PARAM_BUFFERS_stride, number(stride)),
            Property::new(
                sys::SPA_PARAM_BUFFERS_dataType,
                choice(ChoiceEnum::Flags {
                    default: kinds,
                    flags: vec![],
                }),
            ),
        ],
    }
}

fn write(object: Object) -> Result<Vec<u8>, CastError> {
    let bytes = std::io::Cursor::new(Vec::new());
    PodSerializer::serialize(bytes, &Value::Object(object))
        .map(|(bytes, _)| bytes.into_inner())
        .map_err(|error| CastError::PipeWire(format!("{error:?}")))
}

fn pod(bytes: &[u8]) -> Result<&Pod, CastError> {
    Pod::from_bytes(bytes).ok_or_else(|| CastError::PipeWire("a description is broken".into()))
}

/// So that a descriptor can be given to PipeWire's loop.
const _: fn(&Screen) -> i32 = |screen| screen.as_fd().as_raw_fd();

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_format_is_understood_by_ourselves() {
        // What the other side answers looks like this, with one value for each choice.
        let answer = object!(
            SpaTypes::ObjectParamFormat,
            ParamType::Format,
            property!(FormatProperties::MediaType, Id, MediaType::Video),
            property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
            property!(FormatProperties::VideoFormat, Id, VideoFormat::RGBA),
            property!(
                FormatProperties::VideoSize,
                Rectangle,
                Rectangle {
                    width: 640,
                    height: 480
                }
            ),
            property!(
                FormatProperties::VideoMaxFramerate,
                Fraction,
                Fraction { num: 30, denom: 1 }
            ),
        );
        let bytes = write(answer).unwrap();
        let agreed = read_format(pod(&bytes).unwrap()).unwrap();
        assert_eq!((agreed.order, agreed.size), (Order::Rgba, (640, 480)));
        assert_eq!(agreed.least.as_millis(), 30);
        assert!(pod(&write(format((1, 1))).unwrap()).is_ok());
        assert!(pod(&write(buffers((u32::MAX, u32::MAX))).unwrap()).is_ok());
    }
}
