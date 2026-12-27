use crate::bus::Bus;
use crate::mock::{Call, Mock};
use crate::{PATIENCE, contract, until};
use doma_platform::Error;
use doma_platform::region::{FakeRegion, Region, RegionState, SystemRegion};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

#[async_trait::async_trait]
trait World: Sync {
    fn region(&self) -> &dyn Region;
    /// A new version of the system changes both.
    async fn change(&self, time_zone: &str, language: &str);
    fn is_built_in(&self);
    fn deny(&self);
    fn never(&self);
}

contract!(
    knows_the_time_zone_and_the_language,
    changes_the_time_zone,
    notices_a_new_version_of_the_system,
    says_when_the_system_has_one_built_in,
    the_clock_is_set_by_hand_or_from_the_internet,
    a_refusal_changes_nothing,
    gives_up_on_an_answer_that_never_comes,
);

fn state(time_zone: &str, language: &str) -> RegionState {
    RegionState {
        time_zone: Some(time_zone.into()),
        language: Some(language.into()),
        automatic: Some(true),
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

async fn says_when_the_system_has_one_built_in(world: &dyn World) {
    world.is_built_in();
    let answer = world.region().set_time_zone("Asia/Tokyo").await;
    assert_eq!(
        answer,
        Err(Error::Refused(
            "The time zone is built into this version of your system, so it can't be changed here."
                .into()
        ))
    );
}

async fn the_clock_is_set_by_hand_or_from_the_internet(world: &dyn World) {
    let region = world.region();
    let christmas = "2026-12-24T18:00:00Z".parse().unwrap();
    let refused = Err(Error::Refused(
        "The time comes from the internet. Turn that off first to set the clock yourself.".into(),
    ));
    assert_eq!(region.set_time(christmas).await, refused);
    region.set_automatic(false).await.unwrap();
    assert_eq!(region.state().borrow().automatic, Some(false));
    region.set_time(christmas).await.unwrap();
    region.set_automatic(true).await.unwrap();
    assert_eq!(region.state().borrow().automatic, Some(true));
    assert_eq!(region.set_time(christmas).await, refused);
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
    fn is_built_in(&self) {
        let text =
            "The time zone is built into this version of your system, so it can't be changed here.";
        self.0.script().fail(Error::Refused(text.into()));
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn never(&self) {
        self.0.script().never();
    }
}

// Stand-ins for timedated and systemd, and a folder that looks like `/etc`. What timedated does follows its manual page, and
// the two units are those of `nix/modules/clock.nix`.

const TIME: &str = "org.freedesktop.timedate1";
const SYSTEMD: &str = "org.freedesktop.systemd1";

struct Real {
    _bus: Bus,
    time: Mock,
    systemd: Mock,
    etc: TempDir,
    region: SystemRegion,
}

/// Both NixOS and timedated put a new link in the place of the old one.
fn put(etc: &Path, time_zone: &str) {
    let new = etc.join("new");
    symlink(format!("/etc/zoneinfo/{time_zone}"), &new).unwrap();
    fs::write(etc.join("localtime.name"), time_zone).unwrap();
    fs::rename(&new, etc.join("localtime")).unwrap();
}

async fn answer(etc: PathBuf, call: Call) {
    match call.what.as_str() {
        "ListTimezones" => {
            let zones = vec!["UTC", "Europe/London", "Europe/Berlin", "Asia/Tokyo"];
            call.answer(&zones).await;
        }
        "SetTimezone" => {
            let body = call.message.body();
            let (name, interactive): (String, bool) = body.deserialize().unwrap();
            assert!(!interactive);
            if name.starts_with("Mars") {
                let name = "org.freedesktop.DBus.Error.InvalidArgs";
                let text = "Invalid or not installed time zone 'Mars/Base'";
                return call.refuse(name, text).await;
            }
            put(&etc, &name);
            call.answer(&()).await;
        }
        "SetTime" => {
            let body = call.message.body();
            let (to, relative, interactive): (i64, bool, bool) = body.deserialize().unwrap();
            assert_eq!(
                (to, relative, interactive),
                (1_798_135_200_000_000, false, false)
            );
            if etc.join("clock/automatic").exists() {
                let name = "org.freedesktop.timedate1.AutomaticTimeSyncEnabled";
                let text = "Automatic time synchronization is enabled";
                return call.refuse(name, text).await;
            }
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
}

async fn start_unit(etc: PathBuf, call: Call) {
    let body = call.message.body();
    let (unit, mode): (String, String) = body.deserialize().unwrap();
    assert_eq!(mode, "replace");
    let (from, to) = match (call.what.as_str(), unit.as_str()) {
        ("Manager.StartUnit", "doma-clock-automatic.service") => ("by-hand", "automatic"),
        ("Manager.StartUnit", "doma-clock-by-hand.service") => ("automatic", "by-hand"),
        ("Manager.RestartUnit", "doma-keep-time-zone.service") => {
            fs::copy(etc.join("localtime.name"), etc.join("clock/zone")).unwrap();
            let job = zbus::ObjectPath::try_from("/org/freedesktop/systemd1/job/8").unwrap();
            return call.answer(&job).await;
        }
        other => panic!("there is no {other:?}"),
    };
    // systemd answers as soon as it has noted the job.
    let job = zbus::ObjectPath::try_from("/org/freedesktop/systemd1/job/7").unwrap();
    call.answer(&job).await;
    fs::rename(etc.join("clock").join(from), etc.join("clock").join(to)).unwrap();
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let etc = tempfile::tempdir().unwrap();
        put(etc.path(), "Europe/Berlin");
        fs::write(etc.path().join("locale.conf"), "LANG=en_US.UTF-8\n").unwrap();
        let clock = etc.path().join("clock");
        fs::create_dir(&clock).unwrap();
        fs::write(clock.join("automatic"), "").unwrap();
        let folder = etc.path().to_owned();
        let time = Mock::new(TIME, None, move |call| answer(folder.clone(), call));
        time.start(&bus).await;
        let folder = etc.path().to_owned();
        let systemd = Mock::new(SYSTEMD, None, move |call| start_unit(folder.clone(), call));
        systemd.start(&bus).await;
        let region = SystemRegion::with(&bus.connect().await, etc.path(), &clock, PATIENCE);
        Real {
            _bus: bus,
            time,
            systemd,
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
        put(self.etc.path(), time_zone);
        let new = self.etc.path().join("new");
        fs::write(&new, format!("LANG={language}\n")).unwrap();
        fs::rename(&new, self.etc.path().join("locale.conf")).unwrap();
    }
    fn is_built_in(&self) {
        // As the real one says it when `SYSTEMD_ETC_LOCALTIME` is in a read-only place, which is how NixOS starts it.
        self.time
            .fail("System.Error.EROFS", "Read-only file system");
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
async fn the_time_zone_is_known_without_the_service() {
    crate::soon(async {
        let real = Real::new().await;
        real.time.stop().await;
        let mut now = real.region.state();
        real.change("UTC", "en_US.UTF-8").await;
        until(&mut now, |s| s.time_zone.as_deref() == Some("UTC")).await;
        let answer = real.region.set_time_zone("Asia/Tokyo").await;
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    })
    .await;
}

#[tokio::test]
async fn a_new_time_zone_is_kept_for_the_next_start() {
    crate::soon(async {
        let real = Real::new().await;
        real.region.set_time_zone("Asia/Tokyo").await.unwrap();
        let kept = fs::read_to_string(real.etc.path().join("clock/zone"));
        assert_eq!(kept.unwrap(), "Asia/Tokyo");
        // One that stays the same is left alone.
        real.region.set_time_zone("Mars/Base").await.unwrap_err();
        assert_eq!(real.systemd.calls(), ["Manager.RestartUnit"]);
    })
    .await;
}

/// On a system that gets its time some other way, such as one whose owner has another program for it.
#[tokio::test]
async fn a_system_without_the_switch_says_so() {
    crate::soon(async {
        let real = Real::new().await;
        let mut now = real.region.state();
        fs::remove_file(real.etc.path().join("clock/automatic")).unwrap();
        until(&mut now, |s| s.automatic.is_none()).await;
        let text = "Unit doma-clock-by-hand.service not found.";
        real.systemd
            .fail("org.freedesktop.systemd1.NoSuchUnit", text);
        let answer = real.region.set_automatic(false).await;
        assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    })
    .await;
}
