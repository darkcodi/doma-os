//! nextest may emit several suite started/finished pairs for one test binary,
//! especially when ignored and parallel cases are mixed. Each completed case
//! appears once, but the ignored totals can be repeated in each partial summary.

use super::{MAX_TESTS, MAX_UNITS, Output, Suite, Test, string};
use serde_json::Value;

impl Output {
    pub(super) fn nextest(&mut self, message: &Value) -> bool {
        let event = message["event"].as_str().unwrap_or_default();
        let elapsed = message["exec_time"]
            .as_f64()
            .map(|s| (s * 1000.0).round() as u64);
        if message["type"] == "suite" && event == "started" {
            let details = &message["nextest"];
            self.suite = string(&details["test_binary"]);
            let key = (
                string(&details["crate"]),
                string(&details["kind"]),
                self.suite.clone(),
            );
            if !self.suite.is_empty()
                && let Some(index) = self.nextest_suites.get(&key)
            {
                self.active_suite = Some(*index);
                return false;
            }
            self.active_suite = None;
            if self.report.suites.len() < MAX_UNITS {
                let index = self.report.suites.len();
                self.active_suite = Some(index);
                self.nextest_suites.insert(key, index);
                self.report.suites.push(Suite {
                    name: self.suite.clone(),
                    ..Suite::default()
                });
            }
            return true;
        }
        if message["type"] == "suite" {
            if let Some(index) = self.active_suite {
                let suite = &mut self.report.suites[index];
                let total = ["passed", "failed", "ignored", "filtered_out"]
                    .iter()
                    .fold(0u64, |sum, field| {
                        sum.saturating_add(message[*field].as_u64().unwrap_or_default())
                    });
                let done = suite.passed + suite.failed + suite.ignored;
                suite.filtered = suite.filtered.max(total.saturating_sub(done));
                if let Some(ms) = elapsed {
                    suite.elapsed_ms =
                        Some(suite.elapsed_ms.unwrap_or_default().saturating_add(ms));
                }
            }
        } else if matches!(event, "ok" | "failed" | "ignored")
            && self.report.tests.len() < MAX_TESTS
        {
            let raw = message["name"].as_str().unwrap_or_default();
            let (suite, name) = raw.split_once('$').unwrap_or((&self.suite, raw));
            if self.suite.is_empty() {
                self.suite = suite.to_string();
            }
            if let Some(index) = self.active_suite {
                let suite = &mut self.report.suites[index];
                suite.filtered = suite.filtered.saturating_sub(1);
                match event {
                    "ok" => suite.passed += 1,
                    "failed" => suite.failed += 1,
                    _ => suite.ignored += 1,
                }
            }
            self.report.tests.push(Test {
                name: name.to_string(),
                suite: self.suite.clone(),
                result: if event == "ok" { "passed" } else { event }.into(),
                observed: false,
                elapsed_ms: elapsed,
            });
        }
        false
    }
}
