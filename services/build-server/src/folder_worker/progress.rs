//! Nix's internal-json stream has separate counters for progress and start/stop
//! pairs for elapsed time. A stop never counts as a successful package.

use crate::folder::{MAX_BUILDS, WorkerEvent, store_parts};
use anyhow::Result;
use doma_build_engine::{Event, Span};
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

// From Nix's logging.hh. A result of type 105 may also be a byte count on
// an individual transfer. Only trust IDs introduced by these two starts.
const DOWNLOADS: u64 = 103;
const BUILDS: u64 = 104;
const BUILD: u64 = 105;
const PROGRESS: u64 = 105;
const LOG_LINE: u64 = 101;
const DIAGNOSTIC: usize = 4096;

#[derive(Default)]
struct Counter {
    id: Option<u64>,
    done: u64,
    total: u64,
}

#[derive(Default)]
pub(super) struct Watch {
    builds: Counter,
    downloads: Counter,
    sent: Option<((u64, u64), Instant)>,
    tail: Vec<u8>,
    active: BTreeMap<u64, (Instant, String)>,
    pub(super) spans: Vec<(Instant, Span)>,
}

impl Watch {
    pub(super) fn update(
        &mut self,
        event: Event,
        emit: &mut dyn FnMut(WorkerEvent) -> Result<()>,
    ) -> Result<()> {
        match event {
            Event::Stderr(line) => {
                self.line(&line);
                // Coalesce bursts of downloads rather than rewriting both
                // histories for every package. A sample also flushes the last
                // change when a long compilation follows a burst.
                if self
                    .sent
                    .is_some_and(|(_, time)| time.elapsed() < Duration::from_millis(250))
                {
                    return Ok(());
                }
            }
            Event::Usage(sample) => {
                emit(WorkerEvent::Usage(sample))?;
                if sample.is_none() {
                    return Ok(());
                }
            }
            _ => return Ok(()),
        }
        if let Some((done, total)) = self.counts()
            && self.sent.is_none_or(|(last, _)| last != (done, total))
        {
            emit(WorkerEvent::Progress { done, total })?;
            self.sent = Some(((done, total), Instant::now()));
        }
        Ok(())
    }

    fn counts(&self) -> Option<(u64, u64)> {
        let done = self.builds.done.checked_add(self.downloads.done)?;
        let total = self.builds.total.checked_add(self.downloads.total)?;
        // Nix may still discover more work or fail. Leave completion to the
        // successful exit and the next stage.
        (done < total).then_some((done, total))
    }

    fn line(&mut self, line: &[u8]) {
        let Some(json) = line
            .strip_prefix(b"@nix ")
            .filter(|bytes| bytes.len() <= 64 * 1024)
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        else {
            self.log(line);
            return;
        };
        self.message(&json, Instant::now());
    }

    fn message(&mut self, json: &Value, now: Instant) {
        let fields = &json["fields"];
        match (
            json["action"].as_str(),
            json["type"].as_u64(),
            json["id"].as_u64(),
        ) {
            (Some("start"), Some(BUILD), Some(id)) => {
                // Only the derivation's package name belongs in history.
                // Text, logs, paths, machine names and other fields stay out.
                if self.active.len() + self.spans.len() < MAX_BUILDS
                    && let Some(path) = fields[0].as_str().and_then(|p| p.strip_suffix(".drv"))
                    && let Some((_, name)) = store_parts(path)
                {
                    self.active.insert(id, (now, name.to_owned()));
                }
            }
            (Some("stop"), _, Some(id)) => {
                if let Some((start, name)) = self.active.remove(&id) {
                    self.spans.push((
                        start,
                        Span {
                            kind: "Build".into(),
                            name,
                            elapsed_ms: now.duration_since(start).as_millis() as u64,
                            // Nix reports neither resource use nor exit status
                            // for this interval, only for the enclosing command.
                            ..Default::default()
                        },
                    ));
                }
            }
            (Some("start"), Some(kind @ (BUILDS | DOWNLOADS)), Some(id)) => {
                let counter = if kind == BUILDS {
                    &mut self.builds
                } else {
                    &mut self.downloads
                };
                *counter = Counter {
                    id: Some(id),
                    ..Default::default()
                };
            }
            (Some("result"), Some(PROGRESS), Some(id)) => {
                if let Some(counter) = [&mut self.builds, &mut self.downloads]
                    .into_iter()
                    .find(|c| c.id == Some(id))
                    && let (Some(done), Some(total)) = (fields[0].as_u64(), fields[1].as_u64())
                    && done <= total
                {
                    counter.done = done;
                    counter.total = total;
                }
            }
            (Some("msg"), _, _) => self.log(json["msg"].as_str().unwrap_or_default().as_bytes()),
            (Some("result"), Some(LOG_LINE), _) => {
                self.log(fields[0].as_str().unwrap_or_default().as_bytes());
            }
            _ => {}
        }
    }

    fn log(&mut self, line: &[u8]) {
        let line = line.trim_ascii_end();
        if line.is_empty() {
            return;
        }
        let line = &line[line.len().saturating_sub(DIAGNOSTIC - 1)..];
        let discard = (self.tail.len() + line.len() + 1).saturating_sub(DIAGNOSTIC);
        self.tail.drain(..discard);
        self.tail.extend_from_slice(line);
        self.tail.push(b'\n');
    }

    pub(super) fn diagnostic(&self) -> String {
        String::from_utf8_lossy(&self.tail).trim().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_build_engine::Usage;
    use serde_json::json;

    #[test]
    fn folder_timings_match_overlapping_builds_by_id_and_keep_only_package_names() {
        let mut watch = Watch::default();
        let zero = Instant::now();
        let activity = |id, name: &str| {
            json!({
                "action": "start", "id": id, "type": 105, "text": "private details",
                "fields": [format!("/nix/store/{}-{name}.drv", "a".repeat(32)), "private host", 1, 1]
            })
        };
        let mut send = |ms, message| watch.message(&message, zero + Duration::from_millis(ms));
        send(10, activity(7, "doma-editor-1.0"));
        send(11, activity(9, "doma-library"));
        send(12, activity(12, "unmatched"));
        send(
            13,
            json!({"action":"result", "type":105, "id":7, "fields":[50, 60]}),
        );
        send(14, json!({"action":"stop","id":9}));
        send(15, json!({"action":"stop","id":9}));
        send(120, json!({"action":"stop","id":7}));
        assert_eq!(watch.spans.len(), 2);
        let (start, inner) = &watch.spans[0];
        assert_eq!(*start, zero + Duration::from_millis(11));
        assert_eq!(inner.name, "doma-library");
        assert_eq!(inner.elapsed_ms, 3);
        let (start, outer) = &watch.spans[1];
        assert_eq!(*start, zero + Duration::from_millis(10));
        assert_eq!(outer.name, "doma-editor-1.0");
        assert_eq!(outer.kind, "Build");
        assert_eq!(
            (outer.elapsed_ms, outer.cpu_ms, outer.peak_kib),
            (110, 0, 0)
        );
        assert_eq!(watch.counts(), None);
    }

    #[test]
    fn folder_timings_bound_open_and_finished_builds_and_ignore_untrusted_text() {
        let mut watch = Watch::default();
        let now = Instant::now();
        let build = |id: usize, path: &str| {
            json!({
                "action": "start", "id": id, "type": 105, "fields": [path]
            })
        };
        let base = format!("/nix/store/{}-", "a".repeat(32));
        for path in [
            "/private/credentials.drv".into(),
            format!("{base}no-suffix"),
            format!("{base}private/credentials.drv"),
            format!("{base}bad\nname.drv"),
            format!("{base}{}.drv", "b".repeat(212)),
        ] {
            watch.message(&build(1, &path), now);
            watch.message(&json!({"action":"stop","id":1}), now);
        }
        assert!(watch.spans.is_empty());
        let path = format!("{base}doma-editor.drv");
        for id in 0..=MAX_BUILDS {
            watch.message(&build(id, &path), now);
        }
        assert_eq!(watch.active.len(), MAX_BUILDS);
        for id in 0..=MAX_BUILDS {
            watch.message(&json!({"action":"stop","id":id}), now);
        }
        watch.message(&build(1, &path), now);
        assert!(watch.active.is_empty());
        assert_eq!(watch.spans.len(), MAX_BUILDS);
    }

    #[test]
    fn folder_progress_counts_finished_packages_and_excludes_transfer_bytes() -> Result<()> {
        let mut watch = Watch::default();
        let mut counts = Vec::new();
        let mut emit = |event| {
            if let WorkerEvent::Progress { done, total } = event {
                counts.push((done, total));
            }
            Ok(())
        };
        for line in [
            r#"@nix {"action":"start","id":3,"type":104}"#,
            r#"@nix {"action":"start","id":4,"type":103}"#,
            r#"@nix {"action":"result","fields":[0,0,0,0],"id":3,"type":105}"#,
            r#"@nix {"action":"result","fields":[0,1580,0,0],"id":3,"type":105}"#,
            r#"@nix {"action":"result","fields":[1030,1030,0,0],"id":4,"type":105}"#,
            r#"@nix {"action":"result","fields":[1313,1580,1,0],"id":3,"type":105}"#,
            r#"@nix {"action":"start","id":7,"type":105}"#,
            r#"@nix {"action":"stop","id":7}"#,
            r#"@nix {"action":"result","fields":[5000000,6000000],"id":8,"type":105}"#,
        ] {
            watch.update(Event::Stderr(line.into()), &mut emit)?;
        }
        let sample = Event::Usage(Some(Usage::default()));
        watch.update(sample.clone(), &mut emit)?;
        watch.update(sample, &mut emit)?;
        assert_eq!(counts.first(), Some(&(0, 1580)));
        assert_eq!(counts.last(), Some(&(2343, 2610)));
        assert_eq!(counts.iter().filter(|v| **v == (2343, 2610)).count(), 1);
        watch.line(br#"@nix {"action":"result","fields":[1313,1600],"id":3,"type":105}"#);
        assert_eq!(watch.counts(), Some((2343, 2630)));
        watch.line(br#"@nix {"action":"result","fields":[1600,1600],"id":3,"type":105}"#);
        assert_eq!(watch.counts(), None);
        Ok(())
    }

    #[test]
    fn folder_progress_preserves_bounded_errors_without_inventing_totals() {
        let mut watch = Watch::default();
        watch.log(&vec![b'a'; 100_000]);
        for line in [
            "@nix {broken",
            "ordinary stderr",
            r#"@nix {"action":"result","fields":["a build error"],"type":101}"#,
            r#"@nix {"action":"msg","msg":"error: could not finish"}"#,
            r#"@nix {"action":"result","fields":[20,30],"id":7,"type":105}"#,
            r#"@nix {"action":"start","id":7,"type":104}"#,
            r#"@nix {"action":"result","fields":[31,30],"id":7,"type":105}"#,
            r#"@nix {"action":"result","fields":["30",31],"id":7,"type":105}"#,
        ] {
            watch.line(line.as_bytes());
        }
        assert_eq!(watch.counts(), None);
        assert_eq!(watch.tail.len(), DIAGNOSTIC);
        assert!(
            watch
                .diagnostic()
                .ends_with("ordinary stderr\na build error\nerror: could not finish")
        );
        watch.line(br#"@nix {"action":"start","id":8,"type":103}"#);
        watch.line(
            br#"@nix {"action":"result","fields":[1,18446744073709551615],"id":7,"type":105}"#,
        );
        watch.line(br#"@nix {"action":"result","fields":[0,1],"id":8,"type":105}"#);
        assert_eq!(watch.counts(), None);
    }
}
