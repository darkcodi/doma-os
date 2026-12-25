//! A service on the private bus, made of plain data: objects with interfaces and properties, and one function that answers
//! requests. It sends the same signals as a service built with GDBus, and can answer late, refuse or stay silent.

use crate::bus::Bus;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;
use zbus::message::{Message, Type};
use zbus::{Connection, DynamicType, MatchRule, MessageStream, ObjectPath, OwnedVariant, Variant};

pub type Values = HashMap<String, OwnedVariant>;
type Objects = BTreeMap<String, BTreeMap<String, Values>>;
type Answer = Arc<dyn Fn(Call) -> BoxFuture<'static, ()> + Send + Sync>;

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const TREE: &str = "org.freedesktop.DBus.ObjectManager";

/// Properties of one interface.
pub fn values<const N: usize>(values: [(&str, Variant<'_>); N]) -> Values {
    values
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.try_into_owned().unwrap()))
        .collect()
}

pub fn path(path: &str) -> Variant<'static> {
    ObjectPath::try_from(path.to_owned()).unwrap().into()
}

pub fn paths(paths: &[&str]) -> Variant<'static> {
    let paths: Vec<ObjectPath<'static>> = paths
        .iter()
        .map(|path| ObjectPath::try_from((*path).to_owned()).unwrap())
        .collect();
    paths.into()
}

#[derive(Clone)]
pub struct Mock(Arc<Inner>);

struct Inner {
    name: &'static str,
    /// Where its object manager is, if it has one.
    root: Option<&'static str>,
    answer: Answer,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    connection: Option<Connection>,
    serving: Option<tokio::task::JoinHandle<()>>,
    objects: Objects,
    next: VecDeque<Next>,
    /// Holds back everything that is only being read.
    reads: Option<watch::Receiver<bool>>,
    calls: Vec<String>,
}

enum Next {
    Fail(String, String),
    Wait(watch::Receiver<bool>),
    Never,
}

/// Holds something back until it is dropped.
pub struct Gate(watch::Sender<bool>);

impl Gate {
    pub fn open(self) {}
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

fn gate() -> (Gate, watch::Receiver<bool>) {
    let (gate, waiting) = watch::channel(false);
    (Gate(gate), waiting)
}

/// One request to the mock.
pub struct Call {
    pub mock: Mock,
    pub path: String,
    /// Interface and method, without what all interfaces of the service have in common. Setting a property is called `Set `
    /// and its name.
    pub what: String,
    pub message: Message,
    connection: Connection,
}

impl Call {
    pub fn sender(&self) -> String {
        self.message.header().sender().unwrap().to_string()
    }

    pub async fn answer<B: serde::Serialize + DynamicType>(&self, body: &B) {
        // The caller may be gone by now.
        let _ = self.connection.reply(&self.message.header(), body).await;
    }

    pub async fn refuse(&self, name: &str, text: &str) {
        let _ = self
            .connection
            .reply_error(&self.message.header(), name, &text)
            .await;
    }

    /// Asks somebody else on the bus, as a service does that calls back.
    pub async fn ask<B: serde::Serialize + DynamicType>(
        &self,
        whom: &str,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> zbus::Result<Message> {
        self.connection
            .call_method(Some(whom), path, Some(interface), method, body)
            .await
    }

    /// The value of a property that is being set.
    pub fn value(&self) -> OwnedVariant {
        let body = self.message.body();
        let (_, _, value): (String, String, OwnedVariant) = body.deserialize().unwrap();
        value
    }
}

impl Mock {
    /// Serves nothing before [`start`](Mock::start).
    pub fn new<F, Fut>(name: &'static str, root: Option<&'static str>, answer: F) -> Mock
    where
        F: Fn(Call) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        Mock(Arc::new(Inner {
            name,
            root,
            answer: Arc::new(move |call| Box::pin(answer(call))),
            state: Mutex::default(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub async fn start(&self, bus: &Bus) {
        let connection = bus.connect().await;
        let rule = MatchRule::builder()
            .msg_type(Type::MethodCall)
            .build()
            .unwrap();
        let mut calls = MessageStream::for_match_rule(rule, &connection, None)
            .await
            .unwrap();
        self.state().connection = Some(connection.clone());
        connection.request_name(self.0.name).await.unwrap();
        let mock = self.clone();
        let serving = tokio::spawn(async move {
            while let Some(Ok(message)) = calls.next().await {
                tokio::spawn(mock.clone().serve(connection.clone(), message));
            }
        });
        self.state().serving = Some(serving);
    }

    /// The service ends, as if it had crashed.
    pub async fn stop(&self) {
        let (connection, serving) = {
            let mut state = self.state();
            (state.connection.take(), state.serving.take())
        };
        if let Some(serving) = serving {
            serving.abort();
        }
        if let Some(connection) = connection {
            connection.close().await.unwrap();
        }
    }

    async fn serve(self, connection: Connection, message: Message) {
        let header = message.header();
        let path = header.path().unwrap().to_string();
        let interface = header.interface().unwrap().to_string();
        let member = header.member().unwrap().to_string();
        let reading = matches!(
            (interface.as_str(), member.as_str()),
            (PROPERTIES, "Get" | "GetAll") | (TREE, "GetManagedObjects") | (_, "GetSettings")
        );
        let common = format!("{}.", self.0.name);
        let what = match (interface.as_str(), member.as_str()) {
            (PROPERTIES, "Set") => {
                let body = message.body();
                let (_, name, _): (String, String, OwnedVariant) = body.deserialize().unwrap();
                format!("Set {name}")
            }
            (interface, member) => {
                let whole = format!("{interface}.{member}");
                whole.strip_prefix(&common).unwrap_or(&whole).to_owned()
            }
        };
        let call = Call {
            mock: self.clone(),
            path,
            what,
            message: message.clone(),
            connection,
        };
        if reading {
            let reads = self.state().reads.clone();
            if let Some(mut reads) = reads {
                let _ = reads.wait_for(|open| *open).await;
            }
        } else {
            let next = {
                let mut state = self.state();
                state.calls.push(call.what.clone());
                state.next.pop_front()
            };
            match next {
                None => {}
                Some(Next::Fail(name, text)) => return call.refuse(&name, &text).await,
                Some(Next::Wait(mut gate)) => {
                    let _ = gate.wait_for(|open| *open).await;
                }
                Some(Next::Never) => return,
            }
        }
        match (interface.as_str(), member.as_str()) {
            (PROPERTIES, "GetAll") => {
                let body = message.body();
                let interface: String = body.deserialize().unwrap();
                let found = self.read(|objects| {
                    objects
                        .get(&call.path)
                        .and_then(|object| object.get(&interface))
                        .map(copy)
                });
                match found {
                    Some(values) => call.answer(&values).await,
                    None => {
                        let name = "org.freedesktop.DBus.Error.UnknownObject";
                        call.refuse(name, "No such object").await;
                    }
                }
            }
            (TREE, "GetManagedObjects") if self.0.root == Some(call.path.as_str()) => {
                let all: HashMap<ObjectPath<'static>, HashMap<String, Values>> =
                    self.read(|objects| {
                        let objects = objects.iter().map(|(path, object)| {
                            let object = object.iter().map(|(name, all)| (name.clone(), copy(all)));
                            (
                                ObjectPath::try_from(path.clone()).unwrap(),
                                object.collect(),
                            )
                        });
                        objects.collect()
                    });
                call.answer(&all).await;
            }
            _ => (self.0.answer)(call).await,
        }
    }

    pub fn read<T>(&self, read: impl FnOnce(&Objects) -> T) -> T {
        read(&self.state().objects)
    }

    pub fn has(&self, path: &str) -> bool {
        self.read(|objects| objects.contains_key(path))
    }

    /// The value of a property.
    pub fn get<T: TryFrom<OwnedVariant>>(
        &self,
        path: &str,
        interface: &str,
        name: &str,
    ) -> Option<T> {
        self.read(|objects| {
            let value = objects.get(path)?.get(interface)?.get(name)?;
            T::try_from(value.try_clone().unwrap()).ok()
        })
    }

    async fn emit<B>(&self, path: &str, interface: &str, member: &str, body: &B)
    where
        B: serde::Serialize + DynamicType,
    {
        let connection = self.state().connection.clone();
        if let Some(connection) = connection {
            connection
                .emit_signal(None::<&str>, path, interface, member, body)
                .await
                .unwrap();
        }
    }

    /// A signal of its own.
    pub async fn signal<B>(&self, path: &str, interface: &str, member: &str, body: &B)
    where
        B: serde::Serialize + DynamicType,
    {
        self.emit(path, interface, member, body).await;
    }

    /// Adds an object, or interfaces to one.
    pub async fn add<const N: usize>(&self, path: &str, interfaces: [(&str, Values); N]) {
        let mut added: HashMap<String, Values> = HashMap::new();
        {
            let mut state = self.state();
            let object = state.objects.entry(path.to_owned()).or_default();
            for (name, values) in interfaces {
                added.insert(name.to_owned(), copy(&values));
                object.insert(name.to_owned(), values);
            }
        }
        if let Some(root) = self.0.root {
            let path = ObjectPath::try_from(path).unwrap();
            self.emit(root, TREE, "InterfacesAdded", &(path, added))
                .await;
        }
    }

    pub async fn remove(&self, path: &str) {
        let removed = self.state().objects.remove(path);
        if let (Some(root), Some(removed)) = (self.0.root, removed) {
            let names: Vec<String> = removed.into_keys().collect();
            let path = ObjectPath::try_from(path).unwrap();
            self.emit(root, TREE, "InterfacesRemoved", &(path, names))
                .await;
        }
    }

    /// Takes one interface away from an object.
    pub async fn remove_interface(&self, path: &str, interface: &str) {
        let removed = match self.state().objects.get_mut(path) {
            Some(object) => object.remove(interface).is_some(),
            None => false,
        };
        if let (Some(root), true) = (self.0.root, removed) {
            let path = ObjectPath::try_from(path).unwrap();
            self.emit(root, TREE, "InterfacesRemoved", &(path, vec![interface]))
                .await;
        }
    }

    /// Changes anything and tells nobody.
    pub fn quietly(&self, change: impl FnOnce(&mut Objects)) {
        change(&mut self.state().objects);
    }

    /// Changes a property and says so.
    pub async fn set(&self, path: &str, interface: &str, name: &str, value: Variant<'_>) {
        let value = value.try_into_owned().unwrap();
        self.put(path, interface, name, value.try_clone().unwrap());
        let changed = HashMap::from([(name, value)]);
        self.emit(
            path,
            PROPERTIES,
            "PropertiesChanged",
            &(interface, changed, Vec::<String>::new()),
        )
        .await;
    }

    /// Changes a property and tells nobody.
    pub fn put(&self, path: &str, interface: &str, name: &str, value: OwnedVariant) {
        let mut state = self.state();
        let object = state.objects.entry(path.to_owned()).or_default();
        object
            .entry(interface.to_owned())
            .or_default()
            .insert(name.to_owned(), value);
    }

    /// A property doesn't exist any more.
    pub async fn drop_value(&self, path: &str, interface: &str, name: &str) {
        if let Some(object) = self.state().objects.get_mut(path)
            && let Some(values) = object.get_mut(interface)
        {
            values.remove(name);
        }
        self.emit(
            path,
            PROPERTIES,
            "PropertiesChanged",
            &(interface, Values::new(), vec![name]),
        )
        .await;
    }

    /// The next request fails with this.
    pub fn fail(&self, name: &str, text: &str) {
        let next = Next::Fail(name.to_owned(), text.to_owned());
        self.state().next.push_back(next);
    }

    /// The next request waits.
    pub fn hold(&self) -> Gate {
        let (gate, waiting) = gate();
        self.state().next.push_back(Next::Wait(waiting));
        gate
    }

    /// The next request gets no answer.
    pub fn never(&self) {
        self.state().next.push_back(Next::Never);
    }

    /// From now on, everything that is only being read waits.
    pub fn hold_reads(&self) -> Gate {
        let (gate, waiting) = gate();
        self.state().reads = Some(waiting);
        gate
    }

    /// Every request so far that wasn't only reading.
    pub fn calls(&self) -> Vec<String> {
        self.state().calls.clone()
    }
}

fn copy(values: &Values) -> Values {
    values
        .iter()
        .map(|(name, value)| (name.clone(), value.try_clone().unwrap()))
        .collect()
}
