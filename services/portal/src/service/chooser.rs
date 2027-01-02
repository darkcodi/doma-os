//! `org.freedesktop.impl.portal.FileChooser`: opening and saving.

use doma_launch_proof::picker::Access;
use std::collections::HashMap;

use zbus::{OwnedObjectPath, fdo, message::Header};

use super::{
    Portal, Reply, asking, declined, ended, only_the_frontend,
    options::{self, Options, RawFilter},
    value,
};
use crate::{
    dialogs::{Answer, FilesRequest, Purpose, Request, uri},
    rooms,
};

pub struct FileChooser(pub(super) Portal);

/// The window for a question, before anything that is special about one of the methods.
fn request(
    app: &str,
    window: &str,
    title: &str,
    options: &Options,
    purpose: Purpose,
) -> (FilesRequest, Vec<RawFilter>) {
    let (filters, filter) = options::filters(options);
    let request = FilesRequest {
        asking: asking(app, window),
        title: title.to_owned(),
        accept: options::get(options, "accept_label"),
        purpose,
        folder: options::path(options, "current_folder"),
        filters: filters.iter().map(options::filter).collect(),
        filter,
        choices: options::choices(options),
        room: false,
    };
    (request, filters)
}

/// What saving begins with. The file that is saved again says more than a suggestion.
fn saving(options: &Options) -> (String, Option<std::path::PathBuf>) {
    let current = options::path(options, "current_file");
    let name = options::get::<String>(options, "current_name");
    let of_file = current.as_ref().and_then(|file| file.file_name());
    let of_file = of_file.map(|name| name.to_string_lossy().into_owned());
    let folder = current.as_ref().and_then(|file| file.parent());
    (name.or(of_file).unwrap_or_default(), folder.map(Into::into))
}

fn reply(answer: Option<Answer>, filters: &[RawFilter], opens: bool) -> Reply {
    match answer {
        Some(Answer::Files {
            files,
            filter,
            choices,
        }) if !files.is_empty() => {
            let uris: Vec<String> = files.iter().map(|file| uri::of(file)).collect();
            let mut results = HashMap::from([
                ("uris".to_owned(), value(uris)),
                ("choices".to_owned(), value(choices)),
            ]);
            if let Some(filter) = filter.and_then(|index| filters.get(index)) {
                results.insert("current_filter".into(), value(filter.clone()));
            }
            if opens {
                // An app that may read a file the owner picked may also save it again.
                results.insert("writable".into(), value(true));
            }
            (0, results)
        }
        Some(Answer::No) => declined(),
        _ => ended(),
    }
}

impl FileChooser {
    async fn ask(
        &self,
        bus: &zbus::Connection,
        handle: OwnedObjectPath,
        (mut request, filters): (FilesRequest, Vec<RawFilter>),
        writable: bool,
    ) -> Reply {
        let opens = matches!(request.purpose, Purpose::Open { .. });
        let folders = matches!(request.purpose, Purpose::Open { folders: true, .. });
        let Ok(caller) = self
            .0
            .caller(bus, handle.as_str(), &request.asking.id)
            .await
        else {
            return ended();
        };
        let read_only = caller.managed() && opens && !writable;
        let access = if read_only {
            Access::Read
        } else {
            Access::Change
        };
        if let Some(app) = caller.app() {
            request.asking = asking(app, &request.asking.window);
        }
        let handle_name = handle.clone();
        request.room = caller.app().is_some();
        let work = async {
            let answer = self.0.ask(Request::Files(request)).await;
            if let Some(Answer::Files { files, .. }) = &answer {
                if !rooms::chosen(bus, &caller, files, folders, access).await {
                    return ended();
                }
                if !rooms::picked(bus, handle_name.as_str(), files, &caller).await || !caller.live()
                {
                    return ended();
                }
            }
            reply(answer, &filters, opens && !read_only)
        };
        self.0.answer(bus, handle, work).await
    }
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl FileChooser {
    #[allow(clippy::too_many_arguments)]
    async fn open_file(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let purpose = Purpose::Open {
            multiple: options::is_on(&options, "multiple"),
            folders: options::is_on(&options, "directory"),
        };
        let request = request(app_id, parent_window, title, &options, purpose);
        Ok(self
            .ask(bus, handle, request, options::is_on(&options, "writable"))
            .await)
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_file(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let (name, folder) = saving(&options);
        let purpose = Purpose::Save { name };
        let (mut request, filters) = request(app_id, parent_window, title, &options, purpose);
        request.folder = folder.or(request.folder);
        Ok(self.ask(bus, handle, (request, filters), true).await)
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_files(
        &self,
        handle: OwnedObjectPath,
        app_id: &str,
        parent_window: &str,
        title: &str,
        options: Options,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> fdo::Result<Reply> {
        only_the_frontend(&header, bus).await?;
        let purpose = Purpose::SaveAll {
            names: options::names(&options, "files"),
        };
        let request = request(app_id, parent_window, title, &options, purpose);
        Ok(self.ask(bus, handle, request, true).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_saved_again_stays_where_it_is() {
        let file = value(b"/home/ana/Projects/shots.toml\0".to_vec());
        let mut options = Options::from([("current_file".to_owned(), file)]);
        assert_eq!(
            saving(&options),
            ("shots.toml".into(), Some("/home/ana/Projects".into()))
        );
        options.insert("current_name".into(), value("other.toml"));
        assert_eq!(saving(&options).0, "other.toml");
        assert_eq!(saving(&Options::new()), (String::new(), None));
    }

    #[test]
    fn an_answer_without_files_is_no_yes() {
        let answer = |files: Vec<std::path::PathBuf>| Answer::Files {
            files,
            filter: Some(9),
            choices: vec![],
        };
        assert_eq!(reply(Some(answer(vec![])), &[], true).0, 2);
        assert_eq!(reply(Some(Answer::No), &[], true).0, 1);
        assert_eq!(reply(None, &[], true).0, 2, "a window that crashed");
        let (code, results) = reply(Some(answer(vec!["/a b".into()])), &[], true);
        assert_eq!(code, 0);
        assert!(!results.contains_key("current_filter"));
        let uris: Vec<String> = options::get(&results, "uris").unwrap();
        assert_eq!(uris, ["file:///a%20b"]);
    }
}
