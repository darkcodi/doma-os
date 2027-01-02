//! `org.freedesktop.impl.portal.Access`: a question with two answers, such as whether an app may use the camera.
//!
//! For an app in a room, the permission service knows the answer about the camera, or asks for it. xdg-desktop-portal would
//! remember it for good, so `doma-room` tells it about every change.

use std::collections::HashMap;

use zbus::{OwnedObjectPath, fdo, message::Header};

use super::{
    Portal, Reply, asking, declined, ended, only_the_frontend,
    options::{self, Options},
    value,
};
use crate::{
    dialogs::{AccessRequest, Answer, Request},
    rooms,
};
use doma_permissions::Verdict;

/// What `org.freedesktop.portal.Camera` shows in its question.
const CAMERA: &str = "camera-web-symbolic";
/// And `org.freedesktop.portal.Screenshot`.
const SCREENSHOT: &str = "applets-screenshooter-symbolic";

pub struct Access(pub(super) Portal);

#[zbus::interface(name = "org.freedesktop.impl.portal.Access")]
impl Access {
    #[allow(clippy::too_many_arguments)]
    async fn access_dialog(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        title: String,
        subtitle: String,
        body: String,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let caller = self.0.caller(bus, handle.as_str(), app_id).await?;
        let icon: Option<String> = options::get(&options, "icon");
        // The icon is xdg-desktop-portal's own, and says which of its portals asks.
        if let Some(icon) = icon
            .as_deref()
            .filter(|icon| [CAMERA, SCREENSHOT].contains(icon))
            && let Some(app) = caller.app()
        {
            // An error is the one answer that xdg-desktop-portal doesn't remember.
            let no = |why: String| fdo::Error::Failed(why);
            if app_id.is_empty() {
                let why =
                    format!("There is no {app}.desktop. A yes would count for every such app.");
                tracing::warn!(app, "{why}");
                return Err(no(why));
            }
            // The real question comes with the picture itself, see `screenshot.rs`.
            if icon == SCREENSHOT {
                return Ok((0, HashMap::new()));
            }
            let work = async {
                match rooms::ask(bus, app, &doma_permissions::Request::Camera).await {
                    Verdict::Yes if caller.live() => (0, HashMap::new()),
                    _ => declined(),
                }
            };
            let reply = self.0.answer(bus, handle, work).await;
            return match reply.0 {
                0 => Ok(reply),
                _ => Err(no("The owner doesn't want that.".into())),
            };
        }
        let request = Request::Access(AccessRequest {
            asking: asking(app_id, parent_window),
            title,
            subtitle,
            body,
            allow: options::get(&options, "grant_label"),
            deny: options::get(&options, "deny_label"),
            icon,
            choices: options::choices(&options),
        });
        let work = async {
            match self.0.ask(request).await {
                Some(Answer::Allowed { choices }) => {
                    (0, HashMap::from([("choices".to_owned(), value(choices))]))
                }
                Some(Answer::No) => declined(),
                _ => ended(),
            }
        };
        Ok(self.0.answer(bus, handle, work).await)
    }
}
