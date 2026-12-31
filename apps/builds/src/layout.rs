//! Read layout, server settings and tools together. The selected report,
//! filter, measurements and output are never part of a profile change.

use crate::{Message, Monitor, News, jobs::view};
use doma_build_server::State;
use doma_bus::preferences::{self, Builds};
use doma_profile::BuildMonitorSettings as Layout;
use doma_toolkit::{Cx, Look};
use std::time::Duration;

type Write = Box<dyn Fn(String, Layout, Layout, &mut Cx<Message>)>;

#[derive(Default)]
pub(super) struct Preferences {
    pub(super) write: Option<Write>,
    pub(super) target: String,
    pub(super) editor: Option<State>,
    loaded: Option<Layout>,
    writing: Option<(Layout, Layout)>,
    dirty: bool,
    quitting: bool,
}

impl Monitor {
    pub(super) fn follow_profile(&mut self, cx: &mut Cx<Message>) {
        self.preferences.write = Some(Box::new(|target, before, layout, cx| {
            cx.spawn(async move {
                let result = preferences::write("build-monitor", &target, &before, &layout).await;
                Message(News::LayoutSaved(target, result.map_err(|e| e.to_string())))
            });
        }));
        cx.listen(|sender| async move {
            let result = preferences::watch("builds", |result| {
                sender.send(Message(match result {
                    Ok((target, settings)) => News::Layout(target, Box::new(settings)),
                    Err(e) => News::ProfileUnavailable(e.to_string()),
                }));
            })
            .await;
            if let Err(e) = result {
                sender.send(Message(News::ProfileUnavailable(e.to_string())));
            }
        });
    }

    pub(super) fn restore_layout(
        &mut self,
        target: String,
        settings: Builds,
        cx: &mut Cx<Message>,
    ) {
        let switched = self.preferences.target != target;
        if switched {
            // Unapplied limits, a pending package selection or a pairing code
            // belong only to the computer that was showing when edited.
            self.options.resources = Default::default();
            self.options.tools = Default::default();
            self.options.invitation = None;
            self.options.wizard = None;
            self.options.asks_off = false;
            self.preferences.writing = None;
            self.preferences.dirty = false;
            if self.preferences.quitting {
                cx.quit();
                return;
            }
        }
        let prefs = &mut self.preferences;
        prefs.target = target;
        if let Some(reader) = &self.reader {
            let editor = reader.state.with_profile(prefs.target.clone(), &settings);
            match editor.and_then(|state| Ok((state.tool_settings()?, state))) {
                Ok((tools, state)) => {
                    let host = doma_build_server::Settings::from(&settings.server);
                    self.options
                        .resources
                        .refresh(self.options.host.limits, host.limits);
                    self.options.host = host;
                    self.options.preferred_remote = settings.server.remote;
                    self.options.tools.saved = tools;
                    prefs.editor = Some(state);
                }
                Err(error) => {
                    prefs.editor = None;
                    self.error = Some(error.to_string());
                }
            }
        }
        let layout = settings.monitor;
        // Profile notifications can also concern another app. An echo of our
        // own write must not move the divider back in the middle of a drag.
        if !switched && (prefs.loaded.as_ref() == Some(&layout) || prefs.dirty) {
            return;
        }
        prefs.loaded = Some(layout.clone());
        if prefs
            .writing
            .as_ref()
            .is_some_and(|(_, written)| written == &layout)
        {
            return;
        }
        prefs.dirty = false;
        let sizes = &Look::built_in().size.builds;
        self.split = layout
            .split
            .filter(|v| v.is_finite() && *v >= sizes.history[1]);
        self.wrap = layout.wrap;
        self.columns = view::columns(false, false).restored(&serde_json::json!(layout.columns));
        self.live_columns =
            view::columns(true, false).restored(&serde_json::json!(layout.live_columns));
        self.sort();
        self.reveal_selection(cx);
    }

    pub(super) fn layout_changed(&mut self, cx: &mut Cx<Message>) {
        let prefs = &mut self.preferences;
        if prefs.loaded.is_some() && !prefs.dirty {
            prefs.dirty = true;
            // Coalesce many pointer moves. At rest there is no timer.
            if prefs.writing.is_none() {
                cx.after(Duration::from_millis(350), Message(News::SaveLayout));
            }
        }
    }

    pub(super) fn flush_layout(&mut self, cx: &mut Cx<Message>) {
        let prefs = &mut self.preferences;
        if prefs.writing.is_some() {
            return;
        }
        if std::mem::take(&mut prefs.dirty)
            && let Some(write) = &prefs.write
        {
            let layout = Layout {
                split: self.split,
                wrap: self.wrap,
                columns: serde_json::from_value(self.columns.saved()).unwrap_or_default(),
                live_columns: serde_json::from_value(self.live_columns.saved())
                    .ok()
                    .filter(|columns: &doma_profile::ColumnSettings| {
                        *columns != Default::default()
                    }),
            };
            if let Some(before) = &prefs.loaded
                && before != &layout
            {
                prefs.writing = Some((before.clone(), layout.clone()));
                write(prefs.target.clone(), before.clone(), layout, cx);
                return;
            }
        }
        if prefs.quitting {
            cx.quit();
        }
    }

    pub(super) fn layout_saved(
        &mut self,
        target: String,
        result: Result<(), String>,
        cx: &mut Cx<Message>,
    ) {
        let prefs = &mut self.preferences;
        if prefs.target != target {
            return;
        }
        let written = prefs.writing.take();
        if let Err(e) = result {
            prefs.quitting = false;
            prefs.dirty = false;
            self.error = Some(format!(
                "The Build Monitor layout could not be saved in your profile. {e}"
            ));
            return;
        }
        if let Some((before, after)) = written
            && prefs.loaded.as_ref() == Some(&before)
        {
            prefs.loaded = Some(after);
        }
        self.flush_layout(cx);
    }

    pub(super) fn close_monitor(&mut self, cx: &mut Cx<Message>) {
        self.preferences.quitting = true;
        self.flush_layout(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{APP, MAIN};
    use doma_build_server::{Record, State};
    use doma_toolkit::Harness;
    use std::sync::mpsc;

    #[test]
    fn profile_restores_only_layout_and_close_flushes_the_last_edit() {
        let temp = tempfile::tempdir().unwrap();
        let state = State::new(temp.path().join("history"), temp.path().join("cache"));
        state.history().unwrap();
        let item = Record {
            id: "f".repeat(32),
            project: "private-checkout".into(),
            args: vec!["build".into()],
            status: Some(0),
            ..Default::default()
        };
        std::fs::write(
            state.history_dir().join(format!("{}.json", item.id)),
            serde_json::to_vec(&item).unwrap(),
        )
        .unwrap();
        let (feed, channel) = mpsc::channel();
        let (send, saved) = mpsc::channel();
        let mut app = Harness::new(APP, move |start, cx| {
            let mut monitor = Monitor::with(start, cx, Ok(state.clone()), crate::Hands::default());
            feed.send(cx.sender()).unwrap();
            let send = send.clone();
            monitor.preferences.write = Some(Box::new(move |target, _, layout, cx| {
                send.send((target.clone(), layout)).unwrap();
                cx.sender().send(Message(News::LayoutSaved(target, Ok(()))));
            }));
            monitor
        });
        let notify = channel.try_recv().unwrap();
        let mut layout = Layout {
            split: Some(140.0),
            wrap: true,
            ..Layout::default()
        };
        layout.columns.widths.insert("status".into(), 150.0);
        layout.columns.widths.insert("made-up".into(), 123.0);
        let live = layout.live_columns.get_or_insert_default();
        live.sort = Some("cpu".into());
        live.backwards = true;
        live.widths.insert("ram".into(), 116.0);
        let profile = |target: &str, monitor| {
            Message(News::Layout(
                target.into(),
                Box::new(Builds {
                    monitor,
                    ..Default::default()
                }),
            ))
        };
        notify.send(profile("original", layout.clone()));
        app.wait();
        assert!(app.saved()["app"].is_null());
        app.pass(Duration::from_secs(1));
        assert!(saved.try_recv().is_err());
        app.click("builds.history.column.time");
        notify.send(profile("original", layout.clone()));
        app.wait();
        app.pass(Duration::from_secs(1));
        let (target, first) = saved.try_recv().unwrap();
        assert_eq!(target, "original");
        assert!(first.wrap);
        assert_eq!(first.split, Some(140.0));
        assert_eq!(first.columns.sort.as_deref(), Some("time"));
        assert_eq!(first.columns.widths.len(), 1);
        assert_eq!(first.columns.widths["status"], 150.0);
        let live = first.live_columns.unwrap();
        assert_eq!(live.sort.as_deref(), Some("cpu"));
        assert!(live.backwards);
        assert_eq!(live.widths["ram"], 116.0);
        // A pending drag must be discarded even on a switch to an identical layout.
        notify.send(profile("second", layout.clone()));
        app.wait();
        app.click("builds.history.column.time");
        notify.send(profile("third", layout));
        app.wait();
        app.pass(Duration::from_secs(1));
        assert!(saved.try_recv().is_err());
        // A profile without Build Monitor settings resets every earlier choice.
        notify.send(profile("last", Layout::default()));
        app.wait();
        app.click("builds.history.column.time");
        app.close(MAIN);
        app.wait();
        let (target, last) = saved.try_recv().unwrap();
        assert_eq!(target, "last");
        assert!(!last.wrap && last.columns.widths.is_empty());
        assert_eq!(last.split, None);
        assert!(last.live_columns.is_none());
        assert!(
            !serde_json::to_string(&last)
                .unwrap()
                .contains("private-checkout")
        );
        assert!(app.has_quit());
    }
}
