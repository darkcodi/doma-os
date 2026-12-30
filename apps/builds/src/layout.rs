//! The profile contains layout choices only. The selected report, filter,
//! measurements and output are never part of a profile change.

use crate::{Message, Monitor, News, jobs::view};
use doma_profile::BuildMonitorSettings as Layout;
use doma_toolkit::{Cx, Look};
use std::time::Duration;

type Write = Box<dyn Fn(Layout, &mut Cx<Message>)>;

#[derive(Default)]
pub(super) struct Preferences {
    write: Option<Write>,
    loaded: Option<Layout>,
    writing: Option<Layout>,
    dirty: bool,
    quitting: bool,
}

impl Monitor {
    pub(super) fn follow_profile(&mut self, cx: &mut Cx<Message>) {
        self.preferences.write = Some(Box::new(|layout, cx| {
            cx.spawn(async move {
                let result = doma_bus::preferences::save("build-monitor", &layout).await;
                Message(News::LayoutSaved(result.map_err(|e| e.to_string())))
            });
        }));
        cx.listen(|sender| async move {
            let result = doma_bus::preferences::follow(|setup| {
                sender.send(Message(News::Layout(
                    setup.build_monitor.unwrap_or_default(),
                )));
            })
            .await;
            if let Err(e) = result {
                sender.send(Message(News::ProfileUnavailable(e.to_string())));
            }
        });
    }

    pub(super) fn restore_layout(&mut self, layout: Layout, cx: &mut Cx<Message>) {
        let prefs = &mut self.preferences;
        // Profile notifications can also concern another app. An echo of our
        // own write must not move the divider back in the middle of a drag.
        if prefs.loaded.as_ref() == Some(&layout) {
            return;
        }
        prefs.loaded = Some(layout.clone());
        if prefs.writing.as_ref() == Some(&layout) {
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
            if prefs.loaded.as_ref() != Some(&layout) {
                prefs.writing = Some(layout.clone());
                write(layout, cx);
                return;
            }
        }
        if prefs.quitting {
            cx.quit();
        }
    }

    pub(super) fn layout_saved(&mut self, result: Result<(), String>, cx: &mut Cx<Message>) {
        let prefs = &mut self.preferences;
        let written = prefs.writing.take();
        if let Err(e) = result {
            prefs.quitting = false;
            prefs.dirty = false;
            self.error = Some(format!(
                "The Build Monitor layout could not be saved in your profile. {e}"
            ));
            return;
        }
        prefs.loaded = written;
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
            let mut monitor = Monitor::with(start, cx, Ok(state.clone()), |_, _| unreachable!());
            feed.send(cx.sender()).unwrap();
            let send = send.clone();
            monitor.preferences.write = Some(Box::new(move |layout, cx| {
                send.send(layout).unwrap();
                cx.sender().send(Message(News::LayoutSaved(Ok(()))));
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
        notify.send(Message(News::Layout(layout.clone())));
        app.wait();
        assert!(app.saved()["app"].is_null());
        app.pass(Duration::from_secs(1));
        assert!(saved.try_recv().is_err());
        app.click("builds.history.column.time");
        notify.send(Message(News::Layout(layout)));
        app.wait();
        app.pass(Duration::from_secs(1));
        let first = saved.try_recv().unwrap();
        assert!(first.wrap);
        assert_eq!(first.split, Some(140.0));
        assert_eq!(first.columns.sort.as_deref(), Some("time"));
        assert_eq!(first.columns.widths.len(), 1);
        assert_eq!(first.columns.widths["status"], 150.0);
        let live = first.live_columns.unwrap();
        assert_eq!(live.sort.as_deref(), Some("cpu"));
        assert!(live.backwards);
        assert_eq!(live.widths["ram"], 116.0);
        // A profile without Build Monitor settings resets every earlier choice.
        notify.send(Message(News::Layout(Layout::default())));
        app.wait();
        app.click("builds.history.column.time");
        app.close(MAIN);
        app.wait();
        let last = saved.try_recv().unwrap();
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
