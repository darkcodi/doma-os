//! `org.freedesktop.impl.portal.Access`: a question with two answers, such as whether an app may use the camera.

use std::collections::HashMap;

use zbus::{OwnedObjectPath, fdo, message::Header};

use super::{
    Portal, Reply, asking, declined, ended, only_the_frontend,
    options::{self, Options},
    value,
};
use crate::dialogs::{AccessRequest, Answer, Request};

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
        let request = Request::Access(AccessRequest {
            asking: asking(app_id, parent_window),
            title,
            subtitle,
            body,
            allow: options::get(&options, "grant_label"),
            deny: options::get(&options, "deny_label"),
            icon: options::get(&options, "icon"),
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
