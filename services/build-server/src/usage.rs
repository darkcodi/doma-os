//! Consumption of live jobs in this history. The same computer can receive
//! jobs and send its own jobs to a different build server at the same time.

use crate::{Record, Usage, state::millis};
use std::time::Duration;

impl Record {
    /// Remaining lifetime of this reading, for a one-shot redraw if a
    /// connection falls silent. Progress messages do not extend it.
    pub fn usage_expires_in(&self) -> Option<Duration> {
        let sample = self.usage?;
        if self.status.is_some() || sample == Usage::default() {
            return None;
        }
        let age = millis().checked_sub(self.usage_updated_ms?)?;
        (age < 3000).then(|| Duration::from_millis(3000 - age))
    }

    /// A running job with missing or expired data still counts as running.
    pub fn current_usage(&self) -> Option<Usage> {
        if self.status.is_some() {
            return None;
        }
        let sample = self.usage?;
        if self.usage_updated_ms.is_some() && self.usage_expires_in().is_none() {
            return Some(Usage::default());
        }
        Some(sample)
    }
}
