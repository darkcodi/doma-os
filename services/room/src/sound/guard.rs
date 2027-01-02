//! What an app in a room sees of PipeWire.
//!
//! The PulseAudio server of the room comes to PipeWire through a socket of its own, which PipeWire knows as a security context. The
//! rule in `data/wireplumber.conf` gives such a client nothing at all, not even an answer. Then this thread, which is an ordinary
//! client, gives it the loudspeakers and what belongs to the app itself. So it never sees what other apps play, or a camera.
//!
//! It sees the microphones only while the owner allows it. PipeWire links nothing to an app that the app can't see, and takes such a
//! link away as soon as the right goes. Meanwhile the app has a microphone that hears nothing, so it neither fails nor finds out.

use anyhow::{Context as _, Result, anyhow};
use doma_launch_proof::Identity;
use pipewire::{
    channel,
    client::{Client, ClientListener},
    context::ContextRc,
    core::{CoreRc, PW_ID_CORE},
    keys,
    main_loop::MainLoopRc,
    metadata::Metadata,
    node::Node,
    permissions::{Permission, PermissionFlags},
    properties::{PropertiesBox, properties},
    registry::{GlobalObject, RegistryRc},
    spa::utils::dict::DictRef,
    types::ObjectType,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::{CString, c_int, c_void};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

/// How `data/wireplumber.conf` recognizes a room.
const ENGINE: &str = "os.doma.Room";
/// The microphone that hears nothing is called this, and then the app.
pub const SILENCE: &str = "doma-silence.";
/// So long the session manager of PipeWire gets to move a recording to the silence, before the microphones disappear.
const MOVES: Duration = Duration::from_millis(150);

#[derive(Debug)]
enum Order {
    /// The room's server has this process. `ruled`: its recordings begin with the silence, whatever the app asks for.
    Serves {
        pid: u32,
        ruled: bool,
    },
    /// The app may hear the microphones, or not any more.
    Allow(bool),
    /// Native capture socket. No PulseAudio server and no simulated device.
    Devices {
        microphone: bool,
        camera: bool,
    },
    /// The recordings have moved, so the microphones disappear.
    Hide,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// The app has a connection, the first one of this server.
    Connected,
    /// The app records something, or has stopped.
    Records(bool),
    Video(bool),
    /// PipeWire has gone.
    Lost,
}

/// Ends with this value, and takes every right with it.
pub struct Guard {
    orders: channel::Sender<Order>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        // The thread may have ended already.
        let _ = self.orders.send(Order::End);
    }
}

impl Guard {
    /// `remote` is the socket of PipeWire, and `None` the usual one. Whoever connects to `listener` is the app. `closes` ends that,
    /// once nobody holds its other end any more. Returns once somebody can connect.
    pub async fn open(
        remote: Option<PathBuf>,
        listener: UnixListener,
        closes: OwnedFd,
        app: String,
        run: String,
    ) -> Result<(Guard, mpsc::UnboundedReceiver<News>)> {
        Self::start(
            remote,
            Door {
                listener,
                closes,
                app,
                run,
                managed: false,
            },
        )
        .await
    }

    pub(super) async fn managed(
        remote: Option<PathBuf>,
        listener: UnixListener,
        closes: OwnedFd,
        who: Identity,
    ) -> Result<(Guard, mpsc::UnboundedReceiver<News>)> {
        let run = format!(
            "{}/{}",
            who.group,
            rustix::net::sockopt::socket_cookie(&listener)?
        );
        Self::start(
            remote,
            Door {
                listener,
                closes,
                app: who.app.clone(),
                run,
                managed: true,
            },
        )
        .await
    }

    async fn start(
        remote: Option<PathBuf>,
        door: Door,
    ) -> Result<(Guard, mpsc::UnboundedReceiver<News>)> {
        let (orders, ordered) = channel::channel();
        let (ready, is_ready) = oneshot::channel();
        let (tell, news) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || {
                let ready = Rc::new(RefCell::new(Some(ready)));
                let ended = guard(remote, door, ordered, &ready, &tell);
                if let Some(ready) = ready.take() {
                    let _ = ready.send(ended.and(Err(anyhow!("PipeWire has gone."))));
                } else if let Err(error) = ended {
                    tracing::warn!("There is no sound any more: {error:#}");
                }
                let _ = tell.send(News::Lost);
            })?;
        // Cancellation while the registry is loading must stop the thread too.
        let guard = Guard { orders };
        is_ready.await.context("The sound can't be watched.")??;
        Ok((guard, news))
    }

    pub fn serves(&self, pid: u32, ruled: bool) {
        let _ = self.orders.send(Order::Serves { pid, ruled });
    }

    pub(super) fn devices(&self, microphone: bool, camera: bool) {
        let _ = self.orders.send(Order::Devices { microphone, camera });
    }

    pub fn allow(&self, yes: bool) {
        let _ = self.orders.send(Order::Allow(yes));
        if !yes {
            let orders = self.orders.clone();
            tokio::spawn(async move {
                tokio::time::sleep(MOVES).await;
                let _ = orders.send(Order::Hide);
            });
        }
    }
}

struct Door {
    listener: UnixListener,
    closes: OwnedFd,
    app: String,
    run: String,
    managed: bool,
}

type Ready = Rc<RefCell<Option<oneshot::Sender<Result<()>>>>>;

/// What there is in PipeWire.
#[derive(Debug, Clone, PartialEq)]
enum Thing {
    Loudspeaker,
    Microphone,
    Camera,
    /// Of this room.
    Silence,
    /// A stream of a client.
    Stream {
        client: u32,
        records: bool,
        video: bool,
    },
    /// Between these two streams or devices.
    Link(u32, u32),
    /// Of a server in a room, by its process.
    Client(u32),
    /// Makes streams.
    Factory,
    /// Which devices are the usual ones.
    Metadata,
}

struct Known {
    app: String,
    managed: Option<String>,
    camera: bool,
    videos: HashSet<u32>,
    registry: RegistryRc,
    core: CoreRc,
    things: HashMap<u32, Thing>,
    /// Connections that nobody has let in. The room's server can be quicker than the news of its number.
    others: HashMap<u32, GlobalObject<PropertiesBox>>,
    checking: HashMap<u32, (ClientListener, Option<Client>)>,
    /// The connections of the room's server.
    clients: HashMap<u32, Client>,
    /// Objects of the crate that hold a connection to what they stand for.
    metadata: Option<Metadata>,
    _silence: Option<Node>,
    /// The number that this one gets only once.
    silence: Option<String>,
    serves: Option<(u32, bool)>,
    allowed: bool,
    /// The microphones are to disappear once the recordings have moved.
    hides: bool,
    recordings: HashSet<u32>,
    news: mpsc::UnboundedSender<News>,
}

impl Known {
    fn may(&self, id: u32, thing: &Thing) -> PermissionFlags {
        let seen = PermissionFlags::R | PermissionFlags::X;
        match thing {
            // A native capture client must not record the speaker monitor.
            Thing::Loudspeaker | Thing::Silence if self.managed.is_some() => {
                PermissionFlags::empty()
            }
            Thing::Loudspeaker | Thing::Silence => seen,
            Thing::Camera if self.camera => seen,
            Thing::Camera => PermissionFlags::empty(),
            Thing::Microphone if self.allowed || self.hides => seen,
            Thing::Microphone => PermissionFlags::empty(),
            Thing::Stream { client, .. } if self.clients.contains_key(client) => {
                seen | PermissionFlags::W
            }
            Thing::Link(from, to) if self.is_own(from) || self.is_own(to) => PermissionFlags::R,
            Thing::Client(_) if self.clients.contains_key(&id) => seen,
            Thing::Stream { .. } | Thing::Link(..) | Thing::Client(_) => PermissionFlags::empty(),
            // Default-device metadata also names sources we denied.
            Thing::Metadata if self.managed.is_some() => PermissionFlags::empty(),
            Thing::Factory | Thing::Metadata => PermissionFlags::R,
        }
    }

    /// Whether this is a stream of the app.
    fn is_own(&self, node: &u32) -> bool {
        matches!(self.things.get(node), Some(Thing::Stream { client, .. }) if self.clients.contains_key(client))
    }

    fn found(&mut self, id: u32, thing: Thing) {
        self.things.insert(id, thing.clone());
        let rights = Permission::new(id, self.may(id, &thing));
        if !rights.permission_flags().is_empty() {
            for client in self.clients.values() {
                client.update_permissions(&[rights]);
            }
        }
        if let Thing::Stream {
            client,
            records: true,
            video,
        } = thing
            && self.clients.contains_key(&client)
        {
            if video && self.managed.is_some() {
                self.videos.insert(id);
                if self.videos.len() == 1 {
                    let _ = self.news.send(News::Video(true));
                }
                return;
            }
            self.recordings.insert(id);
            self.move_recording(id);
            if self.recordings.len() == 1 {
                let _ = self.news.send(News::Records(true));
            }
        }
    }

    fn gone(&mut self, id: u32) {
        self.things.remove(&id);
        self.clients.remove(&id);
        self.others.remove(&id);
        self.checking.remove(&id);
        if self.recordings.remove(&id) && self.recordings.is_empty() {
            let _ = self.news.send(News::Records(false));
        }
        if self.videos.remove(&id) && self.videos.is_empty() {
            let _ = self.news.send(News::Video(false));
        }
    }

    /// Lets all connections of the room's server in that aren't yet.
    fn let_in_server(&mut self) {
        let Some((server, _)) = self.serves else {
            return;
        };
        let things = &self.things;
        let is_server = |id: &u32| things.get(id) == Some(&Thing::Client(server));
        let new: Vec<u32> = self.others.keys().copied().filter(is_server).collect();
        for id in new {
            let Some(object) = self.others.remove(&id) else {
                continue;
            };
            match self.registry.bind(&object) {
                Ok(client) => self.let_in(id, client),
                Err(error) => tracing::warn!("The app has no sound: {error}"),
            }
        }
    }

    /// Lets a new connection of the room's server in. The right to talk at all comes last, so it sees everything at once.
    fn let_in(&mut self, id: u32, client: Client) {
        self.clients.insert(id, client);
        let mut rights: Vec<Permission> = self
            .things
            .iter()
            .map(|(id, thing)| Permission::new(*id, self.may(*id, thing)))
            .filter(|right| !right.permission_flags().is_empty())
            .collect();
        rights.push(Permission::new(
            PW_ID_CORE,
            PermissionFlags::R | PermissionFlags::X,
        ));
        self.clients[&id].update_permissions(&rights);
        if self.clients.len() == 1 {
            let _ = self.news.send(News::Connected);
        }
    }

    /// Where a recording gets its sound from: the usual microphone, or the silence.
    fn move_recording(&self, node: u32) {
        let (Some(metadata), Some((_, ruled))) = (&self.metadata, self.serves) else {
            return;
        };
        let to = match (self.allowed, ruled) {
            // It begins there by itself.
            (true, false) | (false, true) => None,
            (true, true) => Some("-1"),
            (false, false) => self.silence.as_deref(),
        };
        metadata.set_property(node, "target.object", to.map(|_| "Spa:Id"), to);
    }

    fn allow(&mut self, yes: bool) {
        if self.allowed == yes {
            return;
        }
        self.allowed = yes;
        self.hides = !yes;
        if yes {
            self.tell_about_microphones();
        } else if self.silence.is_none() {
            self.make_silence();
        }
        for node in &self.recordings {
            self.move_recording(*node);
        }
    }

    fn tell_about_microphones(&self) {
        let rights: Vec<Permission> = self
            .things
            .iter()
            .filter(|(_, thing)| **thing == Thing::Microphone)
            .map(|(id, thing)| Permission::new(*id, self.may(*id, thing)))
            .collect();
        for client in self.clients.values() {
            client.update_permissions(&rights);
        }
    }

    /// Apply revocations immediately, including to clients recording already.
    fn devices(&mut self, microphone: bool, camera: bool) {
        if self.managed.is_none() {
            return;
        }
        self.allowed = microphone;
        self.camera = camera;
        let rights: Vec<_> = self
            .things
            .iter()
            .filter(|(_, thing)| matches!(thing, Thing::Camera | Thing::Microphone))
            .map(|(id, thing)| Permission::new(*id, self.may(*id, thing)))
            .collect();
        for client in self.clients.values() {
            client.update_permissions(&rights);
        }
    }

    /// A microphone that hears nothing. It costs nothing while nobody records.
    fn make_silence(&mut self) {
        let made = self.core.create_object::<Node>(
            "adapter",
            &properties! {
                "factory.name" => "support.null-audio-sink",
                *keys::NODE_NAME => format!("{SILENCE}{}", self.app),
                *keys::NODE_DESCRIPTION => "Microphone",
                *keys::MEDIA_CLASS => "Audio/Source/Virtual",
                "audio.position" => "[ FL FR ]",
                "priority.session" => "0",
                *keys::OBJECT_LINGER => "false",
            },
        );
        match made {
            Ok(node) => self._silence = Some(node),
            Err(error) => tracing::warn!("The app can't record silence: {error}"),
        }
    }
}

fn sort(object: &GlobalObject<&DictRef>, silence: &str, managed: bool) -> Option<Thing> {
    let props = object.props?;
    let number = |key: &str| props.get(key)?.parse::<u32>().ok();
    match &object.type_ {
        ObjectType::Node => {
            if props.get(&keys::NODE_NAME) == Some(silence) {
                return Some(Thing::Silence);
            }
            let class = props.get(&keys::MEDIA_CLASS)?;
            // Only the server creates the proof's trusted sources. A client
            // can publish its own node with any media class and device ID.
            if managed && props.get(&keys::CLIENT_ID).is_some() && !class.starts_with("Stream/") {
                return None;
            }
            match class {
                "Audio/Sink" | "Audio/Sink/Virtual" => Some(Thing::Loudspeaker),
                "Audio/Source" | "Audio/Source/Virtual" | "Audio/Duplex" => Some(Thing::Microphone),
                // A desktop stream must never count as a camera.
                "Video/Source" if number("device.id").is_some() => Some(Thing::Camera),
                _ => {
                    let client = number(&keys::CLIENT_ID)?;
                    let records = class.starts_with("Stream/Input/");
                    let video = class == "Stream/Input/Video";
                    Some(Thing::Stream {
                        client,
                        records,
                        video,
                    })
                }
            }
        }
        ObjectType::Link => Some(Thing::Link(
            number(&keys::LINK_OUTPUT_NODE)?,
            number(&keys::LINK_INPUT_NODE)?,
        )),
        ObjectType::Client => number("pipewire.sec.pid").map(Thing::Client),
        ObjectType::Factory => {
            matches!(props.get(&keys::FACTORY_NAME), Some("client-node")).then_some(Thing::Factory)
        }
        ObjectType::Metadata => matches!(props.get("metadata.name"), Some("default" | "settings"))
            .then_some(Thing::Metadata),
        _ => None,
    }
}

fn guard(
    remote: Option<PathBuf>,
    door: Door,
    ordered: channel::Receiver<Order>,
    ready: &Ready,
    news: &mpsc::UnboundedSender<News>,
) -> Result<()> {
    let main = MainLoopRc::new(None)?;
    let context = ContextRc::new(&main, None)?;
    let remote =
        remote.map(|path| properties! { *keys::REMOTE_NAME => path.display().to_string() });
    let core = context
        .connect_rc(remote)
        .context("PipeWire doesn't answer.")?;
    let registry = core.get_registry_rc()?;
    let silence = format!("{SILENCE}{}", door.app);
    let known = Rc::new(RefCell::new(Known {
        app: door.app.clone(),
        managed: door.managed.then(|| door.run.clone()),
        camera: false,
        videos: HashSet::new(),
        registry: registry.clone(),
        core: core.clone(),
        things: HashMap::new(),
        others: HashMap::new(),
        checking: HashMap::new(),
        clients: HashMap::new(),
        metadata: None,
        _silence: None,
        silence: None,
        serves: None,
        allowed: false,
        hides: false,
        recordings: HashSet::new(),
        news: news.clone(),
    }));
    let failed = Rc::new(RefCell::new(None));
    let needs_context = door.managed;
    let pending = Rc::new(RefCell::new(Some(door)));

    let _registry = registry
        .add_listener_local()
        .global({
            let known = known.clone();
            let door = pending.clone();
            let failed = failed.clone();
            let main = main.clone();
            move |object| {
                if object.type_.to_str() == SECURITY_CONTEXT {
                    let Some(door) = door.take() else { return };
                    let registry = known.borrow().registry.clone();
                    if let Err(error) = open_door(&registry, object.id, &door) {
                        *failed.borrow_mut() = Some(error);
                        main.quit();
                    }
                    return;
                }
                let Some(thing) = sort(object, &silence, needs_context) else {
                    return;
                };
                let other = Rc::downgrade(&known);
                let mut known = known.borrow_mut();
                match &thing {
                    Thing::Metadata if known.metadata.is_none() && is_default(object) => {
                        known.metadata = known.registry.bind(object).ok();
                    }
                    Thing::Silence => {
                        let props = object.props.as_ref();
                        known.silence = props
                            .and_then(|props| props.get("object.serial"))
                            .map(str::to_owned);
                    }
                    Thing::Client(pid) => {
                        if known.managed.is_some() {
                            // The registry global has only the kernel peer PID.
                            // Bind it to get the actual security context.
                            let pid = *pid;
                            if pid != std::process::id() || !known.clients.is_empty() {
                                return;
                            }
                            let Ok(client) = known.registry.bind::<Client, _>(object) else {
                                return;
                            };
                            let id = object.id;
                            let listener = client
                                .add_listener_local()
                                .info(move |info| {
                                    let Some(other) = other.upgrade() else { return };
                                    let mut known = other.borrow_mut();
                                    let Some(run) = &known.managed else { return };
                                    let Some(props) = info.props() else { return };
                                    if info.id() == id
                                        && known.clients.is_empty()
                                        && accepts(&known.app, run, props, pid)
                                        && let Some(client) =
                                            known.checking.get_mut(&id).and_then(|(_, c)| c.take())
                                    {
                                        known.things.insert(id, Thing::Client(pid));
                                        known.let_in(id, client);
                                    }
                                })
                                .register();
                            known.checking.insert(id, (listener, Some(client)));
                            return;
                        }
                        known.things.insert(object.id, thing);
                        known.others.insert(object.id, object.to_owned());
                        return known.let_in_server();
                    }
                    _ => {}
                }
                let is_silence = thing == Thing::Silence;
                known.found(object.id, thing);
                if is_silence {
                    // Whoever records while the microphones go away moves there only now.
                    for node in &known.recordings {
                        known.move_recording(*node);
                    }
                }
            }
        })
        .global_remove({
            let known = known.clone();
            move |id| known.borrow_mut().gone(id)
        })
        .register();

    // After everything that is there now has been named.
    let named = core.sync(0)?;
    let _core = core
        .add_listener_local()
        .done({
            let ready = ready.clone();
            let failed = failed.clone();
            let main = main.clone();
            move |id, seq| {
                if id == PW_ID_CORE
                    && seq == named
                    && failed.borrow().is_none()
                    && let Some(ready) = ready.take()
                {
                    if needs_context && pending.borrow().is_some() {
                        let _ = ready.send(Err(anyhow!("PipeWire has no security context.")));
                        main.quit();
                    } else {
                        let _ = ready.send(Ok(()));
                    }
                }
            }
        })
        .error({
            let (main, failed) = (main.clone(), failed.clone());
            move |id, _, _, message| {
                // Only the connection itself. Something that has just gone is no reason to stop.
                if id == PW_ID_CORE && message.contains("connection") {
                    *failed.borrow_mut() = Some(anyhow!("PipeWire has gone: {message}"));
                    main.quit();
                }
            }
        })
        .register();

    let _orders = ordered.attach(main.loop_(), {
        let main = main.clone();
        move |order| match order {
            Order::End => {
                known.borrow_mut().devices(false, false);
                main.quit();
            }
            Order::Devices { microphone, camera } => known.borrow_mut().devices(microphone, camera),
            Order::Allow(yes) => known.borrow_mut().allow(yes),
            Order::Hide => {
                let mut known = known.borrow_mut();
                if std::mem::take(&mut known.hides) {
                    known.tell_about_microphones();
                }
            }
            Order::Serves { pid, ruled } => {
                let mut known = known.borrow_mut();
                known.serves = Some((pid, ruled));
                if ruled && known.silence.is_none() {
                    known.make_silence();
                }
                known.let_in_server();
            }
        }
    });
    main.run();
    match failed.take() {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// PipeWire must report this live broker on the exact security context
/// made for this connection. Its PID cannot be reused while we run.
/// The original app's kernel pidfd stays with the broker in managed.rs.
fn accepts(app: &str, run: &str, props: &DictRef, pid: u32) -> bool {
    pid == std::process::id()
        && props.get("pipewire.sec.engine") == Some(ENGINE)
        && props.get("pipewire.sec.app-id") == Some(app)
        && props.get("pipewire.sec.instance-id") == Some(run)
}

fn is_default(object: &GlobalObject<&DictRef>) -> bool {
    let props = object.props.as_ref();
    props.and_then(|props| props.get("metadata.name")) == Some("default")
}

const SECURITY_CONTEXT: &str = "PipeWire:Interface:SecurityContext";

/// `pw_security_context_methods` of `pipewire/extensions/security-context.h`, which the crate doesn't have.
#[repr(C)]
struct Methods {
    version: u32,
    add_listener:
        Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *const c_void, *mut c_void) -> c_int>,
    create: Option<
        unsafe extern "C" fn(
            *mut c_void,
            c_int,
            c_int,
            *const pipewire::spa::sys::spa_dict,
        ) -> c_int,
    >,
}

/// PipeWire listens to this socket from now on, and knows that whoever connects is in this room.
fn open_door(registry: &RegistryRc, id: u32, door: &Door) -> Result<()> {
    let kind = CString::new(SECURITY_CONTEXT)?;
    // SAFETY: the registry is alive, and the name lives until the call has returned.
    let context = unsafe {
        pipewire::spa::spa_interface_call_method!(
            registry.as_raw_ptr(),
            pipewire::sys::pw_registry_methods,
            bind,
            id,
            kind.as_ptr(),
            3,
            0
        )
    };
    if context.is_null() {
        return Err(anyhow!("PipeWire has no rooms for apps."));
    }
    let about = properties! {
        "pipewire.sec.engine" => ENGINE,
        "pipewire.sec.app-id" => door.app.as_str(),
        "pipewire.sec.instance-id" => door.run.as_str(),
        // It waits until somebody gives it a right.
        "pipewire.access" => "restricted"
    };
    // SAFETY: `context` was just made for this interface, whose methods begin like `Methods`. PipeWire copies the properties and
    // sends copies of the descriptors.
    let made = unsafe {
        pipewire::spa::spa_interface_call_method!(
            context,
            Methods,
            create,
            door.listener.as_raw_fd(),
            door.closes.as_raw_fd(),
            about.dict().as_raw_ptr()
        )
    };
    match made {
        failed if failed < 0 => Err(std::io::Error::from_raw_os_error(-failed).into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_cannot_declare_itself_a_managed_device() {
        for class in [
            "Audio/Source",
            "Audio/Source/Virtual",
            "Audio/Duplex",
            "Video/Source",
        ] {
            let props = properties! {
                "media.class" => class,
                "device.id" => "99",
                "client.id" => "24",
            };
            let node = GlobalObject {
                id: 42,
                permissions: PermissionFlags::R,
                type_: ObjectType::Node,
                version: 3,
                props: Some(props.dict()),
            };
            assert_eq!(sort(&node, SILENCE, true), None);
            assert!(matches!(
                sort(&node, SILENCE, false),
                Some(Thing::Camera | Thing::Microphone)
            ));
        }
    }

    #[test]
    fn a_pipewire_client_needs_the_right_socket_and_the_live_launch() {
        let broker = std::process::id();
        let props = properties! {
            "pipewire.sec.engine" => ENGINE,
            "pipewire.sec.app-id" => "one",
            "pipewire.sec.instance-id" => "7/14",
            "application.process.id" => broker.to_string(),
        };
        assert!(accepts("one", "7/14", props.dict(), broker));
        assert!(!accepts("one", "7/14", props.dict(), broker + 1));
        assert!(!accepts("two", "7/14", props.dict(), broker));
        assert!(!accepts("one", "8/14", props.dict(), broker));
        assert!(!accepts("one", "7/15", props.dict(), broker));
    }
}
