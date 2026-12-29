//! `org.freedesktop.impl.portal.Access`: a question with two answers, such as whether an app may use the camera.
//!
//! For an app in a room, the permission service knows the answer about the camera, or asks for it.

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
        let icon: Option<String> = options::get(&options, "icon");
        // The icon is xdg-desktop-portal's own, and says which of its portals asks.
        if icon.as_deref() == Some(CAMERA)
            && let Some(app) = self.0.room(bus, handle.as_str()).await
        {
            let work = async {
                match rooms::ask(bus, &app, &doma_permissions::Request::Camera).await {
                    Verdict::Yes => (0, HashMap::new()),
                    _ => declined(),
                }
            };
            return Ok(self.0.answer(bus, handle, work).await);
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
