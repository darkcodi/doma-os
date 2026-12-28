//! Starting and stopping a service of the system. The activation helper does it, which is root, and this program asks the owner
//! before, if a program from outside Doma wants it.

use crate::caller::Caller;
use crate::error::{Failure, Result};
use crate::service::Service;
use doma_units::act::Act;
use std::sync::Arc;

pub async fn act(service: &Arc<Service>, caller: &Caller, name: &str, act: &str) -> Result<()> {
    // Before the prompt shows, so that nobody is asked about something that isn't the name of a service.
    let Some(act) = Act::parse(act).filter(|_| doma_units::is_name(name)) else {
        return Err(Failure::refused(
            "That isn't the name of a service, or not something it can do.",
        ));
    };
    let wants = format!("{} the service {name}", act.word());
    caller.confirm(&service.places, &wants, Vec::new()).await?;
    let Some(bus) = service.helper(doma_bus::ACTIVATION).await? else {
        return Err(Failure::unavailable(
            "Doma's activation helper isn't on this computer, so no service can be started or stopped here.",
        ));
    };
    Ok(doma_bus::ActivationProxy::new(&bus)
        .await?
        .service(name, act.word())
        .await?)
}
