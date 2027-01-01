//! One tray icon of another program: reads it, follows it, and uses it.

use super::menu::{self, Layout};
use super::picture;
use crate::installed::Places;
use crate::model::apps::Icon;
use crate::model::tray::{Item, ItemStatus, Picture};
use crate::model::{ItemUse, plain};
use futures_util::StreamExt;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::Instant;
use zbus::message::{Message, Type};
use zbus::names::OwnedUniqueName;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant, Variant};

const ITEM: &str = "org.kde.StatusNotifierItem";
const MENU: &str = "com.canonical.dbusmenu";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// How long an app may take to answer.
const PATIENCE: Duration = Duration::from_secs(5);
/// Some apps announce an icon before it is there.
const AGAIN: [Duration; 3] = [
    Duration::from_millis(200),
    Duration::from_secs(1),
    Duration::from_secs(4),
];
/// An icon isn't read again sooner than this. Some apps send a new picture many times a second.
const GATHER: Duration = Duration::from_millis(250);
/// How long a menu may keep the owner waiting for its newest lines. After that they are filled in while it is open.
const MENU_PATIENCE: Duration = Duration::from_secs(1);

/// Where an icon is on the bus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub owner: OwnedUniqueName,
    pub path: OwnedObjectPath,
}

impl Address {
    /// `:1.23/StatusNotifierItem`, as other trays write it.
    pub fn key(&self) -> String {
        format!("{}{}", self.owner, self.path)
    }

    /// Reads what [`key`](Address::key) has written.
    pub fn parse(key: &str) -> Option<Address> {
        let slash = key.find('/')?;
        let (owner, path) = key.split_at(slash);
        Some(Address {
            owner: owner.to_owned().try_into().ok()?,
            path: path.to_owned().try_into().ok()?,
        })
    }
}

/// What becomes of an icon.
#[derive(Debug, Clone, PartialEq)]
pub enum Fate {
    Shown(Box<Item>),
    /// The app has quit, or never had one.
    Gone,
}

/// Something to do with it, and where the result goes.
pub type Asked = (ItemUse, tokio::sync::oneshot::Sender<Result<(), String>>);

/// Reads an icon and follows it until its app leaves the bus. `Err` only if the bus itself fails.
pub async fn follow(
    connection: Connection,
    address: Address,
    places: Arc<Places>,
    mut asked: mpsc::UnboundedReceiver<Asked>,
    tell: impl Fn(Fate) + Send + 'static,
) -> zbus::Result<()> {
    let remote = Remote {
        connection,
        address,
        program: tokio::sync::OnceCell::new(),
    };
    let mut leaves = remote.leaves().await?;
    let mut signals = remote.signals(ITEM, remote.address.path.as_str()).await?;
    let mut changed = remote
        .signals(PROPERTIES, remote.address.path.as_str())
        .await?;
    if !remote.is_there().await {
        tell(Fate::Gone);
        return Ok(());
    }

    let mut item: Option<Item> = None;
    let mut menu: Option<(OwnedObjectPath, MessageStream)> = None;
    let mut read_item = true;
    let mut read_menu = true;
    let mut empty = Vec::new();
    let mut tries = AGAIN.iter();
    let mut not_before = Instant::now();
    loop {
        let due = Instant::now() >= not_before;
        if due && read_item {
            read_item = false;
            match remote.read(&places).await {
                Ok((mut new, path)) => {
                    if menu.as_ref().map(|(path, _)| path) != path.as_ref() {
                        menu = match path {
                            Some(path) => {
                                let stream = remote.signals(MENU, path.as_str()).await?;
                                Some((path, stream))
                            }
                            None => None,
                        };
                        read_menu = true;
                    }
                    match item.take() {
                        Some(old) => {
                            new.menu = old.menu;
                            new.only_menu |= old.only_menu;
                        }
                        None => new.only_menu |= !remote.can_be_activated().await,
                    }
                    item = Some(new);
                }
                Err(why) => {
                    tracing::debug!("{} doesn't describe its icon: {why}", remote.address.key());
                    if item.is_none()
                        && let Some(wait) = tries.next()
                    {
                        read_item = true;
                        not_before = Instant::now() + *wait;
                    }
                }
            }
        }
        if due
            && read_menu
            && let Some(item) = &mut item
        {
            read_menu = false;
            let layout = match &menu {
                Some((path, _)) => remote.layout(path).await,
                None => Err("It names none.".into()),
            };
            let read = match layout {
                Ok(layout) => menu::read(&layout),
                Err(why) => {
                    tracing::debug!("{} has no menu: {why}", remote.address.key());
                    menu::Read::default()
                }
            };
            (item.menu, empty) = (read.entries, read.empty);
        }
        if due && let Some(item) = &item {
            tell(Fate::Shown(Box::new(item.clone())));
            not_before = Instant::now() + GATHER;
        }

        let waits = read_item || (read_menu && item.is_some());
        tokio::select! {
            () = gone(&mut leaves) => break,
            Some(_) = signals.next() => read_item = true,
            Some(_) = changed.next() => read_item = true,
            Some(_) = next(&mut menu) => read_menu = true,
            Some((what, answer)) = asked.recv() => {
                let path = menu.as_ref().map(|(path, _)| path);
                let opens = what == ItemUse::MenuOpens;
                let result = remote.act(what, path, &empty).await;
                if opens && result.is_ok() && path.is_some() {
                    // It may be another menu since it was told that it opens.
                    read_menu = true;
                    not_before = Instant::now();
                }
                let _ = answer.send(result);
            }
            // Without news there is no timer, and nothing wakes up.
            () = tokio::time::sleep_until(not_before), if waits => {}
            else => break,
        }
    }
    tell(Fate::Gone);
    Ok(())
}

async fn next(
    menu: &mut Option<(OwnedObjectPath, MessageStream)>,
) -> Option<zbus::Result<Message>> {
    match menu {
        Some((_, stream)) => stream.next().await,
        None => std::future::pending().await,
    }
}

/// Returns when the app has left the bus.
async fn gone(leaves: &mut MessageStream) {
    while let Some(message) = leaves.next().await {
        let Ok(message) = message else { continue };
        let body = message.body();
        if let Ok((_, _, new)) = body.deserialize::<(&str, &str, &str)>()
            && new.is_empty()
        {
            return;
        }
    }
}

struct Remote {
    connection: Connection,
    address: Address,
    program: tokio::sync::OnceCell<Option<String>>,
}

impl Remote {
    async fn signals(&self, interface: &str, path: &str) -> zbus::Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(self.address.owner.as_str())
            .interface(interface)
            .path(path)
            .build()?;
        MessageStream::for_match_rule(rule, &self.connection, None).await
    }

    async fn leaves(&self) -> zbus::Result<MessageStream> {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender("org.freedesktop.DBus")
            .interface("org.freedesktop.DBus")
            .member("NameOwnerChanged")
            .arg(0, self.address.owner.as_str())
            .build()?;
        MessageStream::for_match_rule(rule, &self.connection, None).await
    }

    async fn is_there(&self) -> bool {
        let Ok(bus) = zbus::fdo::DBusProxy::new(&self.connection).await else {
            return false;
        };
        bus.name_has_owner(self.address.owner.inner().clone().into())
            .await
            .unwrap_or(false)
    }

    async fn call<B>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &B,
    ) -> Result<Message, String>
    where
        B: serde::Serialize + zbus::DynamicType + Sync,
    {
        let call = self.connection.call_method(
            Some(self.address.owner.as_str()),
            path,
            Some(interface),
            method,
            body,
        );
        match tokio::time::timeout(PATIENCE, call).await {
            Ok(Ok(message)) => Ok(message),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err("The app doesn't answer.".into()),
        }
    }

    /// Everything about the icon, and where its menu is.
    async fn read(&self, places: &Places) -> Result<(Item, Option<OwnedObjectPath>), String> {
        let path = self.address.path.as_str();
        let reply = self.call(path, PROPERTIES, "GetAll", &ITEM).await?;
        let about: HashMap<String, OwnedVariant> =
            reply.body().deserialize().map_err(|e| e.to_string())?;
        let mut about = About(about);

        let status = match about.text("Status").as_str() {
            "Passive" => ItemStatus::Passive,
            "NeedsAttention" => ItemStatus::NeedsAttention,
            _ => ItemStatus::Active,
        };
        let (hint_title, hint_text) = about.hint();
        let id = plain(&about.text("Id"), 60);
        let mut name = plain(&about.text("Title"), 60);
        if name.is_empty() {
            name = hint_title.clone();
        }
        // Chromium numbers its icons. An address or a number changes with every start,
        // and the title often contains an unread count or the name of a document.
        let program = if name.is_empty() || counted_id(&id) {
            self.program.get_or_init(|| self.program()).await.as_deref()
        } else {
            None
        };
        if name.is_empty() {
            name = program.unwrap_or(&id).to_owned();
        }
        let preference = if counted_id(&id) {
            program.unwrap_or("Unknown")
        } else {
            &id
        };
        let hint = match (hint_title == name, hint_text.is_empty()) {
            (_, true) if hint_title != name => hint_title,
            (_, true) => String::new(),
            (true, false) => hint_text,
            (false, false) if hint_title.is_empty() => hint_text,
            (false, false) => format!("{hint_title}\n{hint_text}"),
        };

        let folder = about.text("IconThemePath");
        let folder = Some(Path::new(&folder)).filter(|folder| folder.is_absolute());
        let attention = status == ItemStatus::NeedsAttention;
        let kinds: &[&str] = if attention { &["Attention", ""] } else { &[""] };
        let mut found = None;
        for kind in kinds {
            let file = places.icon(&about.text(&format!("{kind}IconName")), folder);
            found = match file {
                Some(file) => Some(Picture::Icon(Icon::File(file))),
                None => about
                    .pixmaps(&format!("{kind}IconPixmap"))
                    .map(|pixels| Picture::Pixels(Arc::new(pixels))),
            };
            if found.is_some() {
                break;
            }
        }

        let menu = match about.take("Menu") {
            Some(Variant::ObjectPath(path)) => Some(OwnedObjectPath::from(path)),
            _ => None,
        }
        // What apps say that have none.
        .filter(|path| !matches!(path.as_str(), "/" | "/NO_DBUSMENU"));
        let telegram_muted = id == "TelegramDesktop"
            && match about.text("IconName").as_str() {
                "org.telegram.desktop-mute-symbolic" => true,
                "" if !attention => {
                    matches!(&found, Some(Picture::Pixels(p)) if picture::telegram_muted(p))
                }
                _ => false,
            };
        let item = Item {
            key: self.address.key(),
            id: control_id(&id, &name),
            preference: format!("app.{preference}"),
            name,
            hint,
            status,
            telegram_muted,
            picture: found.unwrap_or_else(|| Picture::Icon(Icon::look("app"))),
            only_menu: matches!(about.take("ItemIsMenu"), Some(Variant::Bool(true))),
            menu: Vec::new(),
        };
        Ok((item, menu))
    }

    /// The name of its program, for an icon that has none.
    async fn program(&self) -> Option<String> {
        let bus = zbus::fdo::DBusProxy::new(&self.connection).await.ok()?;
        let owner = self.address.owner.inner().clone().into();
        let pid = bus.get_connection_unix_process_id(owner).await.ok()?;
        let name = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
        let name = plain(&name, 60);
        let mut letters = name.chars();
        let first = letters.next()?;
        Some(first.to_uppercase().chain(letters).collect())
    }

    /// Some icons have a menu and nothing else, without saying so.
    async fn can_be_activated(&self) -> bool {
        let path = self.address.path.as_str();
        let about = self
            .call(
                path,
                "org.freedesktop.DBus.Introspectable",
                "Introspect",
                &(),
            )
            .await
            .and_then(|reply| {
                reply
                    .body()
                    .deserialize::<String>()
                    .map_err(|e| e.to_string())
            });
        match about {
            Ok(about) if about.contains(ITEM) => about.contains("name=\"Activate\""),
            _ => true,
        }
    }

    async fn layout(&self, path: &OwnedObjectPath) -> Result<Layout, String> {
        let everything: &[&str] = &[];
        let reply = self
            .call(path.as_str(), MENU, "GetLayout", &(0, -1, everything))
            .await?;
        let (_, layout): (u32, Layout) = reply.body().deserialize().map_err(|e| e.to_string())?;
        Ok(layout)
    }

    async fn act(
        &self,
        what: ItemUse,
        menu: Option<&OwnedObjectPath>,
        empty: &[i32],
    ) -> Result<(), String> {
        let path = self.address.path.as_str();
        // The place on the screen is a hint for apps that open a window there, and nobody on Wayland can say it.
        let nowhere = (0, 0);
        match what {
            ItemUse::Activate(token) => {
                // Qt uses the token when the app brings its window to the front. Send both messages
                // in order on the same connection. An app without the extension still gets the click.
                if !token.is_empty()
                    && let Ok(item) =
                        zbus::Proxy::new(&self.connection, self.address.owner.as_str(), path, ITEM)
                            .await
                {
                    let _ = item.call_noreply("ProvideXdgActivationToken", &token).await;
                }
                self.call(path, ITEM, "Activate", &nowhere).await.map(drop)
            }
            ItemUse::Secondary => self
                .call(path, ITEM, "SecondaryActivate", &nowhere)
                .await
                .map(drop),
            ItemUse::Scroll(by) => self
                .call(path, ITEM, "Scroll", &(by, "vertical"))
                .await
                .map(drop),
            ItemUse::MenuOpens => {
                let Some(menu) = menu else {
                    // It has one of its own.
                    return self
                        .call(path, ITEM, "ContextMenu", &nowhere)
                        .await
                        .map(drop);
                };
                // Few apps need to be told, and many don't know this. Then the menu is as it was.
                let ready = async {
                    for id in std::iter::once(&0).chain(empty.iter().take(16)) {
                        let _ = self.call(menu.as_str(), MENU, "AboutToShow", id).await;
                    }
                };
                let _ = tokio::time::timeout(MENU_PATIENCE, ready).await;
                Ok(())
            }
            ItemUse::Choose(id) => {
                let menu = menu.ok_or("The menu is gone.")?;
                let nothing = Variant::from(0i32);
                self.call(
                    menu.as_str(),
                    MENU,
                    "Event",
                    &(id, "clicked", nothing, 0u32),
                )
                .await
                .map(drop)
            }
        }
    }
}

/// The properties of an icon.
struct About(HashMap<String, OwnedVariant>);

impl About {
    fn take(&mut self, name: &str) -> Option<Variant<'static>> {
        self.0.remove(name).map(Variant::from)
    }

    fn text(&self, name: &str) -> String {
        match self.0.get(name).map(|value| &**value) {
            Some(Variant::Str(text)) => text.to_string(),
            _ => String::new(),
        }
    }

    /// The title and the text of the hint. The text can have markup, which is left out.
    fn hint(&mut self) -> (String, String) {
        let Some(Variant::Structure(hint)) = self.take("ToolTip") else {
            return Default::default();
        };
        match hint.fields() {
            [_, _, Variant::Str(title), Variant::Str(text)] => {
                (plain(title, 100), plain(&without_tags(text), 300))
            }
            _ => Default::default(),
        }
    }

    fn pixmaps(&mut self, name: &str) -> Option<crate::model::tray::Pixels> {
        let Some(Variant::Array(pixmaps)) = self.take(name) else {
            return None;
        };
        picture::best(Vec::try_from(pixmaps).ok()?)
    }
}

fn without_tags(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in text.chars() {
        match c {
            '<' => inside = true,
            // `a<br>b` are two words.
            '>' if inside => {
                inside = false;
                out.push(' ');
            }
            _ if inside => {}
            _ => out.push(c),
        }
    }
    out
}

/// A name that can be part of a control's ID.
fn control_id(id: &str, name: &str) -> String {
    let clean = |text: &str| -> String {
        text.chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_lowercase()
    };
    let id = clean(if counted_id(id) { name } else { id });
    if id.is_empty() { "app".into() } else { id }
}

fn counted_id(id: &str) -> bool {
    id.starts_with("chrome_status_icon")
        || id.starts_with([':', '/'])
        || id.chars().all(|c| !c.is_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_survives_being_written_down() {
        let address = Address::parse(":1.23/org/ayatana/NotificationItem/nm").unwrap();
        assert_eq!(address.owner.as_str(), ":1.23");
        assert_eq!(address.path.as_str(), "/org/ayatana/NotificationItem/nm");
        assert_eq!(Address::parse(&address.key()), Some(address));
        for bad in ["", ":1.23", "org.example/a", "/a", ":1.2//"] {
            assert_eq!(Address::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn controls_have_names_that_tests_can_write() {
        assert_eq!(control_id("Nextcloud Sync", "x"), "nextcloud-sync");
        assert_eq!(control_id("chrome_status_icon_1", "Signal"), "signal");
        assert_eq!(control_id("4711", "Steam"), "steam");
        assert_eq!(control_id("", ""), "app");
    }

    #[test]
    fn hints_lose_their_markup() {
        assert_eq!(
            plain(&without_tags("<b>3</b> new<br/>1 < 2"), 100),
            "3 new 1"
        );
    }
}
