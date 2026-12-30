//! What survives in the profile. Printer addresses and driver names can come
//! from strangers. The only driver files we ask CUPS to open are from Doma's list.

use crate::{Cups, Printer, Trouble, cups::is_driverless, drivers};
use doma_profile::PrinterQueue;

impl Printer {
    /// Ignore temporary printers, unfamiliar drivers and unsafe addresses.
    pub fn configuration(&self) -> Option<PrinterQueue> {
        if self.temporary {
            return None;
        }
        let queue = PrinterQueue {
            address: self.address.clone(),
            name: self.name.clone(),
            place: self.place.clone(),
            model: if self.needs_no_driver() {
                None
            } else {
                Some(drivers::exact(self)?.title())
            },
        };
        queue.valid(&self.id).then_some(queue)
    }
}

impl Cups {
    /// Restore the original ID even if the printer now has a different display
    /// name. CUPS uses the same request to replace an existing queue, so check
    /// again just before sending it.
    pub async fn restore_queue(
        &self,
        id: &str,
        queue: &PrinterQueue,
        installed: &[String],
    ) -> Result<(), Trouble> {
        if !queue.valid(id) {
            return Err(Trouble::Refused);
        }
        let description = match &queue.model {
            None if is_driverless(&queue.address) => "everywhere".to_owned(),
            None => return Err(Trouble::NeedsDriver),
            Some(title) => {
                let model = drivers::models()
                    .iter()
                    .find(|model| model.title() == *title);
                let model = model.ok_or(Trouble::NeedsDriver)?;
                let driver = model.driver().ok_or(Trouble::NeedsDriver)?;
                if !installed.iter().any(|name| name == driver.name()) {
                    return Err(Trouble::NeedsDriver);
                }
                model.description().ok_or(Trouble::NeedsDriver)?
            }
        };
        if self
            .look()
            .await?
            .printers
            .iter()
            .any(|p| p.id.eq_ignore_ascii_case(id))
        {
            return Err(Trouble::Refused);
        }
        self.install(id, &queue.address, &queue.name, &queue.place, &description)
            .await
    }
}
