use crate::bus::Bus;
use crate::mock::{Call, Mock, values};
use crate::{PATIENCE, SHORT, contract, until};
use doma_platform::Error;
use doma_platform::region::{FakeRegion, Region, RegionState, SystemRegion};
use std::fs;
use std::os::unix::fs::symlink;
use tempfile::TempDir;

#[async_trait::async_trait]
trait World: Sync {
    fn region(&self) -> &dyn Region;
    /// A new version of the system changes both.
    async fn change(&self, time_zone: &str, language: &str);
    fn from_profile(&self);
    fn deny(&self);
    fn never(&self);
}

contract!(
    knows_the_time_zone_and_the_language,
    changes_the_time_zone,
    notices_a_new_version_of_the_system,
    says_when_the_profile_decides,
    a_refusal_changes_nothing,
    gives_up_on_an_answer_that_never_comes,
);

fn state(time_zone: &str, language: &str) -> RegionState {
    RegionState {
        time_zone: Some(time_zone.into()),
        language: Some(language.into()),
    }
}

async fn knows_the_time_zone_and_the_language(world: &dyn World) {
    let now = world.region().state().borrow().clone();
    assert_eq!(now, state("Europe/Berlin", "en_US.UTF-8"));
    let zones = world.region().time_zones().await.unwrap();
    assert!(
        zones.is_sorted() && zones.iter().any(|zone| zone == "Asia/Tokyo"),
        "{zones:?}"
    );
}

async fn changes_the_time_zone(world: &dyn World) {
    let region = world.region();
    region.set_time_zone("Asia/Tokyo").await.unwrap();
    assert_eq!(*region.state().borrow(), state("Asia/Tokyo", "en_US.UTF-8"));
    let absent = region.set_time_zone("Mars/Base").await;
    assert_eq!(
        absent,
        Err(Error::NotFound(
            "There is no time zone called Mars/Base.".into()
        ))
    );
    assert_eq!(*region.state().borrow(), state("Asia/Tokyo", "en_US.UTF-8"));
}

async fn notices_a_new_version_of_the_system(world: &dyn World) {
    let mut now = world.region().state();
    world.change("Europe/London", "de_DE.UTF-8").await;
    until(&mut now, |s| *s == state("Europe/London", "de_DE.UTF-8")).await;
}

async fn says_when_the_profile_decides(world: &dyn World) {
    world.from_profile();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert_eq!(
        answer,
        Err(Error::Refused(
            "The time zone comes from your profile. Change it there.".into()
        ))
    );
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    world.deny();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(
        *world.region().state().borrow(),
        state("Europe/Berlin", "en_US.UTF-8")
    );
}

async fn gives_up_on_an_answer_that_never_comes(world: &dyn World) {
    world.never();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert!(matches!(answer, Err(Error::Timeout(_))), "{answer:?}");
}

struct Fake(FakeRegion);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeRegion::new().patience(PATIENCE))
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn region(&self) -> &dyn Region {
        &self.0
    }
    async fn change(&self, time_zone: &str, language: &str) {
        self.0.change(time_zone, language);
    }
    fn from_profile(&self) {
        let text = "The time zone comes from your profile. Change it there.";
        self.0.script().fail(Error::Refused(text.into()));
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
}

// The stand-ins for timedated and localed. What they do follows their manual pages.

const TIME: &str = "org.freedesktop.timedate1";
const TIME_AT: &str = "/org/freedesktop/timedate1";
const LOCALE: &str = "org.freedesktop.locale1";
const LOCALE_AT: &str = "/org/freedesktop/locale1";

struct Real {
    bus: Bus,
    time: Mock,
    locale: Mock,
    etc: TempDir,
    region: SystemRegion,
}

async fn answer(call: Call) {
    match call.what.as_str() {
        TIME_LIST => {
            call.answer(&vec!["UTC", "Europe/London", "Europe/Berlin", "Asia/Tokyo"])
                .await
        }
        TIME_SET => {
            let body = call.message.body();
            let (name, interactive): (String, bool) = body.deserialize().unwrap();
            assert!(!interactive);
            if name.starts_with("Mars") {
                let name = "org.freedesktop.DBus.Error.InvalidArgs";
                return call
                    .refuse(name, "Invalid or not installed time zone 'Mars/Base'")
                    .await;
            }
            call.mock.set(TIME_AT, TIME, "Timezone", name.into()).await;
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
}

const TIME_LIST: &str = "ListTimezones";
const TIME_SET: &str = "SetTimezone";

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let time = Mock::new(TIME, None, answer);
        time.add(
            TIME_AT,
            [(TIME, values([("Timezone", "Europe/Berlin".into())]))],
        )
        .await;
        time.start(&bus).await;
        let locale = Mock::new(LOCALE, None, answer);
        let variables = vec!["LANG=en_US.UTF-8", "LC_TIME=de_DE.UTF-8"];
        locale
            .add(
                LOCALE_AT,
                [(LOCALE, values([("Locale", variables.into())]))],
            )
            .await;
        locale.start(&bus).await;
        let etc = tempfile::tempdir().unwrap();
        symlink("/etc/zoneinfo/Europe/Berlin", etc.path().join("localtime")).unwrap();
        fs::write(etc.path().join("locale.conf"), "LANG=en_US.UTF-8\n").unwrap();
        let region = SystemRegion::with(&bus.connect().await, etc.path(), PATIENCE).await;
        Real {
            bus,
            time,
            locale,
            etc,
            region,
        }
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn region(&self) -> &dyn Region {
        &self.region
    }
    async fn change(&self, time_zone: &str, language: &str) {
        // The services only see it when somebody asks them.
        let zone = zbus::Variant::from(time_zone).try_into_owned().unwrap();
        self.time.put(TIME_AT, TIME, "Timezone", zone);
        let variables = zbus::Variant::from(vec![format!("LANG={language}")])
            .try_into_owned()
            .unwrap();
        self.locale.put(LOCALE_AT, LOCALE, "Locale", variables);
        // NixOS puts new files in the place of old ones.
        let new = self.etc.path().join("new");
        symlink(format!("/etc/zoneinfo/{time_zone}"), &new).unwrap();
        fs::rename(&new, self.etc.path().join("localtime")).unwrap();
        fs::write(&new, format!("LANG={language}\n")).unwrap();
        fs::rename(&new, self.etc.path().join("locale.conf")).unwrap();
    }
    fn from_profile(&self) {
        let text =
            "Changing timezone via systemd is not supported when it is set in NixOS configuration.";
        self.time
            .fail("org.freedesktop.DBus.Error.NotSupported", text);
    }
    fn deny(&self) {
        self.time.fail(
            "org.freedesktop.DBus.Error.InteractiveAuthorizationRequired",
            "Interactive authentication required.",
        );
    }
    fn never(&self) {
        self.time.never();
    }
}

#[tokio::test]
async fn a_service_that_goes_to_sleep_changes_nothing() {
    crate::soon(async {
        let real = Real::new().await;
        let mut now = real.region.state();
        // timedated ends after half a minute without a request, and starts with the next one.
        real.time.stop().await;
        real.locale.stop().await;
        real.time.start(&real.bus).await;
        real.time.set(TIME_AT, TIME, "Timezone", "UTC".into()).await;
        until(&mut now, |s| s.time_zone.as_deref() == Some("UTC")).await;
        // The language is still known, although nobody is there to say it.
        assert_eq!(now.borrow().language.as_deref(), Some("en_US.UTF-8"));
        assert_eq!(now.borrow_and_update().time_zone.as_deref(), Some("UTC"));
    })
    .await;
}

#[tokio::test]
async fn slow_services_show_up_late() {
    crate::soon(async {
        let real = Real::new().await;
        let gate = real.time.hold_reads();
        let region = SystemRegion::with(&real.bus.connect().await, real.etc.path(), SHORT).await;
        let mut now = region.state();
        assert_eq!(now.borrow().time_zone, None);
        gate.open();
        until(&mut now, |s| s.time_zone.is_some()).await;
    })
    .await;
}
