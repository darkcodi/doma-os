use crate::bus::Bus;
use crate::mock::{Call, Mock, Values, path, values};
use crate::{PATIENCE, contract, until, when};
use doma_platform::Error;
use doma_platform::drives::{Access, Drive, Drives, DrivesState, FakeDrives, Sort, UDisks, Volume};
use std::any::Any;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use zbus::Variant;

/// Everything around the adapter that a test can change.
#[async_trait::async_trait]
trait World: Sync {
    fn drives(&self) -> &dyn Drives;
    /// Somebody plugs in a stick with this label.
    async fn stick(&self, device: &str, label: &str);
    /// The same, encrypted with the password `correct horse`.
    async fn locked_stick(&self, device: &str, label: &str);
    async fn pull(&self, device: &str);
    fn in_use(&self, volume: &str, in_use: bool);
    fn deny(&self);
    fn hold(&self) -> Box<dyn Any + Send>;
    fn calls(&self) -> usize;
    async fn stop(&self);
    async fn start(&self);
}

contract!(
    lists_a_drive_and_opens_it,
    ejects_by_the_drive_or_a_volume,
    says_when_files_are_still_in_use,
    opens_an_encrypted_drive,
    a_refusal_changes_nothing,
    a_late_answer_blocks_nothing_else,
    survives_a_drive_that_is_just_pulled_out,
    survives_the_end_of_the_service,
);

const SIZE: u64 = 32_000_000_000;

fn access(state: &DrivesState, id: &str) -> Option<Access> {
    state.volume(id).map(|volume| volume.access.clone())
}

async fn plugged(
    world: &dyn World,
    device: &str,
    label: &str,
) -> tokio::sync::watch::Receiver<DrivesState> {
    let mut state = world.drives().state();
    world.stick(device, label).await;
    until(&mut state, |s| s.volume(&format!("{device}1")).is_some()).await;
    state
}

async fn lists_a_drive_and_opens_it(world: &dyn World) {
    let drives = world.drives();
    assert_eq!(
        *drives.state().borrow(),
        DrivesState {
            available: true,
            drives: vec![]
        }
    );
    let mut state = plugged(world, "sdb", "PHOTOS").await;
    plugged(world, "sda", "").await;
    let now = until(&mut state, |s| s.drives.len() == 2).await;
    let list: Vec<_> = now
        .drives
        .iter()
        .map(|d| (d.name.as_str(), d.size, d.device.to_str().unwrap(), d.sort))
        .collect();
    assert_eq!(
        list,
        [
            ("SanDisk Ultra", SIZE, "/dev/sda", Sort::Usb),
            ("SanDisk Ultra", SIZE, "/dev/sdb", Sort::Usb)
        ]
    );
    let volume = &now.drives[1].volumes[0];
    assert_eq!(
        (
            volume.label.as_str(),
            volume.format.as_str(),
            volume.read_only
        ),
        ("PHOTOS", "vfat", false)
    );
    assert_eq!(volume.access, Access::Closed);

    let folder = drives.mount("sdb1").await.unwrap();
    assert_eq!(folder, PathBuf::from("/run/media/amber/PHOTOS"));
    assert_eq!(
        access(&state.borrow(), "sdb1"),
        Some(Access::Open(folder.clone()))
    );
    // Opening it twice is the same as once.
    assert_eq!(drives.mount("sdb1").await, Ok(folder));
    let absent = drives.mount("sdz1").await;
    assert!(matches!(absent, Err(Error::NotFound(_))), "{absent:?}");
}

async fn ejects_by_the_drive_or_a_volume(world: &dyn World) {
    let state = plugged(world, "sdb", "PHOTOS").await;
    world.drives().mount("sdb1").await.unwrap();
    world.drives().eject("sdb1").await.unwrap();
    assert!(state.borrow().drives.is_empty());
    let state = plugged(world, "sdb", "PHOTOS").await;
    let id = state.borrow().drives[0].id.clone();
    world.drives().eject(&id).await.unwrap();
    assert!(state.borrow().drives.is_empty());
    let again = world.drives().eject(&id).await;
    assert!(matches!(again, Err(Error::NotFound(_))), "{again:?}");
}

async fn says_when_files_are_still_in_use(world: &dyn World) {
    let state = plugged(world, "sdb", "PHOTOS").await;
    let folder = world.drives().mount("sdb1").await.unwrap();
    world.in_use("sdb1", true);
    let answer = world.drives().eject("sdb1").await;
    let text = "A program still uses files on PHOTOS. Close it and eject again.";
    assert_eq!(answer, Err(Error::Busy(text.into())));
    assert_eq!(access(&state.borrow(), "sdb1"), Some(Access::Open(folder)));
    world.in_use("sdb1", false);
    world.drives().eject("sdb1").await.unwrap();
}

async fn opens_an_encrypted_drive(world: &dyn World) {
    let drives = world.drives();
    let mut state = drives.state();
    world.locked_stick("sdb", "Private").await;
    let now = until(&mut state, |s| s.volume("sdb1").is_some()).await;
    let volume = now.volume("sdb1").unwrap();
    assert_eq!(
        (volume.label.as_str(), &volume.access),
        ("", &Access::Locked)
    );
    let closed = drives.mount("sdb1").await;
    assert!(matches!(closed, Err(Error::WrongPassword(_))), "{closed:?}");
    let wrong = drives.unlock("sdb1", "wrong horse").await;
    assert!(matches!(wrong, Err(Error::WrongPassword(_))), "{wrong:?}");
    drives.unlock("sdb1", "correct horse").await.unwrap();
    let now = until(&mut state, |s| {
        s.volume("sdb1").is_some_and(|v| v.label == "Private")
    })
    .await;
    assert_eq!(access(&now, "sdb1"), Some(Access::Closed));
    // Again, it changes nothing.
    drives.unlock("sdb1", "correct horse").await.unwrap();
    let folder = drives.mount("sdb1").await.unwrap();
    assert!(folder.ends_with("Private"));
    drives.eject("sdb1").await.unwrap();
    assert!(state.borrow().drives.is_empty());
}

async fn a_refusal_changes_nothing(world: &dyn World) {
    let state = plugged(world, "sdb", "PHOTOS").await;
    world.deny();
    let answer = world.drives().mount("sdb1").await;
    assert!(matches!(answer, Err(Error::Denied(_))), "{answer:?}");
    assert_eq!(access(&state.borrow(), "sdb1"), Some(Access::Closed));
    world.drives().mount("sdb1").await.unwrap();
}

async fn a_late_answer_blocks_nothing_else(world: &dyn World) {
    let mut state = plugged(world, "sdb", "PHOTOS").await;
    world.drives().mount("sdb1").await.unwrap();
    // Writing everything to a slow stick takes a while.
    let gate = world.hold();
    let calls = world.calls();
    let eject = world.drives().eject("sdb1");
    tokio::pin!(eject);
    let others = async {
        when(|| world.calls() > calls).await;
        world.stick("sdc", "MUSIC").await;
        until(&mut state, |s| s.volume("sdc1").is_some()).await;
        world.drives().mount("sdc1").await.unwrap();
    };
    tokio::select! {
        biased;
        answer = &mut eject => panic!("it didn't wait: {answer:?}"),
        () = others => {}
    }
    assert!(state.borrow().volume("sdb1").is_some());
    drop(gate);
    eject.await.unwrap();
    let now = state.borrow();
    assert!(now.volume("sdb1").is_none() && now.volume("sdc1").is_some());
}

async fn survives_a_drive_that_is_just_pulled_out(world: &dyn World) {
    let mut state = plugged(world, "sdb", "PHOTOS").await;
    let gate = world.hold();
    let calls = world.calls();
    let pull = async {
        when(|| world.calls() > calls).await;
        world.pull("sdb").await;
        drop(gate);
    };
    let (answer, ()) = tokio::join!(world.drives().mount("sdb1"), pull);
    assert!(matches!(answer, Err(Error::NotFound(_))), "{answer:?}");
    until(&mut state, |s| s.drives.is_empty()).await;
}

async fn survives_the_end_of_the_service(world: &dyn World) {
    let drives = world.drives();
    let mut state = plugged(world, "sdb", "PHOTOS").await;
    world.stop().await;
    let now = until(&mut state, |s| !s.available).await;
    assert_eq!(now, DrivesState::default());
    for answer in [
        drives.mount("sdb1").await.map(drop),
        drives.unlock("sdb1", "x").await,
        drives.eject("sdb1").await,
    ] {
        assert!(matches!(answer, Err(Error::Unavailable(_))), "{answer:?}");
    }
    world.start().await;
    until(&mut state, |s| s.volume("sdb1").is_some()).await;
    drives.mount("sdb1").await.unwrap();
}

// The fake

struct Fake(FakeDrives);

impl Fake {
    async fn new() -> Fake {
        Fake(FakeDrives::default())
    }

    fn plug(&self, device: &str, label: &str, format: &str, access: Access) {
        self.0.plug(Drive {
            id: format!("SanDisk_Ultra_{device}"),
            name: "SanDisk Ultra".into(),
            size: SIZE,
            device: format!("/dev/{device}").into(),
            sort: Sort::Usb,
            volumes: vec![Volume {
                id: format!("{device}1"),
                label: label.into(),
                size: SIZE,
                format: format.into(),
                read_only: false,
                access,
            }],
        });
    }
}

#[async_trait::async_trait]
impl World for Fake {
    fn drives(&self) -> &dyn Drives {
        &self.0
    }
    async fn stick(&self, device: &str, label: &str) {
        self.plug(device, label, "vfat", Access::Closed);
    }
    async fn locked_stick(&self, device: &str, label: &str) {
        self.0
            .password(&format!("{device}1"), "correct horse", label, "ext4");
        self.plug(device, "", "", Access::Locked);
    }
    async fn pull(&self, device: &str) {
        self.0.pull(&format!("SanDisk_Ultra_{device}"));
    }
    fn in_use(&self, volume: &str, in_use: bool) {
        self.0.in_use(volume, in_use);
    }
    fn deny(&self) {
        self.0.script().deny();
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.0.script().hold())
    }
    fn calls(&self) -> usize {
        self.0.script().calls().len()
    }
    async fn stop(&self) {
        self.0.stop();
    }
    async fn start(&self) {
        self.0.start();
    }
}

// UDisks' stand-in. What it does follows the reference manual of its D-Bus interface.

const ROOT: &str = "/org/freedesktop/UDisks2";
const DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const BLOCK: &str = "org.freedesktop.UDisks2.Block";
const PARTITION: &str = "org.freedesktop.UDisks2.Partition";
const FILESYSTEM: &str = "org.freedesktop.UDisks2.Filesystem";
const ENCRYPTED: &str = "org.freedesktop.UDisks2.Encrypted";

struct Real {
    bus: Bus,
    mock: Mock,
    in_use: Arc<Mutex<BTreeSet<String>>>,
    drives: UDisks,
}

fn file(path: &str) -> Variant<'static> {
    let mut bytes = path.as_bytes().to_vec();
    bytes.push(0);
    bytes.into()
}

fn block(device: &str, drive: &str, label: &str, format: &str) -> Values {
    values([
        ("Device", file(&format!("/dev/{device}"))),
        ("Drive", path(drive)),
        ("Size", SIZE.into()),
        ("IdLabel", label.into()),
        ("IdType", format.into()),
        ("ReadOnly", false.into()),
        ("HintSystem", false.into()),
        ("HintIgnore", false.into()),
    ])
}

fn closed() -> Values {
    values([("MountPoints", Vec::<Vec<u8>>::new().into())])
}

fn at(device: &str) -> String {
    format!("{ROOT}/block_devices/{device}")
}

fn drive_at(device: &str) -> String {
    format!("{ROOT}/drives/SanDisk_Ultra_{device}")
}

fn stick(removable: bool) -> Values {
    values([
        ("Vendor", "SanDisk".into()),
        ("Model", "Ultra".into()),
        ("MediaAvailable", true.into()),
        ("Media", "thumb".into()),
        ("Optical", false.into()),
        ("Ejectable", true.into()),
        ("CanPowerOff", removable.into()),
        ("SiblingId", "/sys/devices/usb1".into()),
    ])
}

impl Real {
    async fn new() -> Real {
        let bus = Bus::start();
        let in_use = Arc::new(Mutex::new(BTreeSet::new()));
        let mock = Mock::new("org.freedesktop.UDisks2", Some(ROOT), {
            let in_use = Arc::clone(&in_use);
            move |call| answer(Arc::clone(&in_use), call)
        });
        // The disk that the computer runs from is never part of the list.
        let mut disk = block("nvme0n1", &drive_at("inside"), "", "");
        disk.extend(values([("HintSystem", true.into())]));
        let mut root = block("nvme0n1p1", &drive_at("inside"), "root", "btrfs");
        root.extend(values([("HintSystem", true.into())]));
        mock.add(&drive_at("inside"), [(DRIVE, stick(false))]).await;
        mock.add(&at("nvme0n1"), [(BLOCK, disk)]).await;
        mock.add(
            &at("nvme0n1p1"),
            [
                (BLOCK, root),
                (PARTITION, Values::new()),
                (FILESYSTEM, closed()),
            ],
        )
        .await;
        // A card reader without a card.
        let mut reader = stick(false);
        reader.extend(values([("MediaAvailable", false.into())]));
        mock.add(&drive_at("reader"), [(DRIVE, reader)]).await;
        mock.add(
            &at("sdr"),
            [(BLOCK, block("sdr", &drive_at("reader"), "", ""))],
        )
        .await;
        mock.start(&bus).await;
        let drives = UDisks::with_patience(&bus.connect().await, PATIENCE).await;
        Real {
            bus,
            mock,
            in_use,
            drives,
        }
    }

    async fn plug(&self, device: &str, sibling: &str, power_off: bool) {
        let drive = drive_at(device);
        let mut shown = stick(power_off);
        shown.extend(values([("SiblingId", sibling.into())]));
        self.mock.add(&drive, [(DRIVE, shown)]).await;
        self.mock
            .add(&at(device), [(BLOCK, block(device, &drive, "", ""))])
            .await;
    }
}

async fn unplug(mock: &Mock, device: &str) {
    mock.remove(&at(&format!("{device}1"))).await;
    mock.remove(&at(&format!("dm_{device}1"))).await;
    mock.remove(&at(device)).await;
    mock.remove(&drive_at(device)).await;
}

async fn answer(in_use: Arc<Mutex<BTreeSet<String>>>, call: Call) {
    let mock = call.mock.clone();
    let device = call.path.rsplit('/').next().unwrap().to_owned();
    let error = |kind: &str| format!("org.freedesktop.UDisks2.Error.{kind}");
    if !mock.has(&call.path) {
        let text = format!("No such interface on object at path {}", call.path);
        return call
            .refuse("org.freedesktop.DBus.Error.UnknownMethod", &text)
            .await;
    }
    let body = call.message.body();
    let polite = |options: &Values| options.contains_key("auth.no_user_interaction");
    match call.what.as_str() {
        "Filesystem.Mount" => {
            let (options,): (Values,) = body.deserialize().unwrap();
            assert!(polite(&options));
            let label: String = mock.get(&call.path, BLOCK, "IdLabel").unwrap();
            let folder = format!(
                "/run/media/amber/{}",
                if label.is_empty() { &device } else { &label }
            );
            let mut bytes = folder.clone().into_bytes();
            bytes.push(0);
            mock.set(&call.path, FILESYSTEM, "MountPoints", vec![bytes].into())
                .await;
            call.answer(&folder).await;
        }
        "Filesystem.Unmount" => {
            let busy = in_use.lock().unwrap().contains(&device);
            if busy {
                return call
                    .refuse(
                        &error("DeviceBusy"),
                        "Error unmounting /dev/sdb1: target is busy",
                    )
                    .await;
            }
            mock.set(
                &call.path,
                FILESYSTEM,
                "MountPoints",
                Vec::<Vec<u8>>::new().into(),
            )
            .await;
            call.answer(&()).await;
        }
        "Encrypted.Unlock" => {
            let (password, options): (String, Values) = body.deserialize().unwrap();
            assert!(polite(&options));
            if password != "correct horse" {
                let text =
                    "Error unlocking /dev/sdb1: Failed to activate device: Operation not permitted";
                return call.refuse(&error("Failed"), text).await;
            }
            let label: String = mock.get(&call.path, "test", "Label").unwrap();
            let clear = at(&format!("dm_{device}"));
            // It belongs to no drive. Only the encrypted block says where it is.
            let content = block(&format!("dm-{device}"), "/", &label, "ext4");
            mock.add(&clear, [(BLOCK, content), (FILESYSTEM, closed())])
                .await;
            mock.set(&call.path, ENCRYPTED, "CleartextDevice", path(&clear))
                .await;
            call.answer(&zbus::ObjectPath::try_from(clear.as_str()).unwrap())
                .await;
        }
        "Encrypted.Lock" => {
            mock.set(&call.path, ENCRYPTED, "CleartextDevice", path("/"))
                .await;
            mock.remove(&at(&format!("dm_{device}"))).await;
            call.answer(&()).await;
        }
        "Drive.PowerOff" | "Drive.Eject" => {
            unplug(&mock, device.strip_prefix("SanDisk_Ultra_").unwrap()).await;
            call.answer(&()).await;
        }
        other => panic!("nobody told the mock about {other}"),
    }
}

#[async_trait::async_trait]
impl World for Real {
    fn drives(&self) -> &dyn Drives {
        &self.drives
    }
    async fn stick(&self, device: &str, label: &str) {
        self.plug(device, device, true).await;
        let part = format!("{device}1");
        let content = block(&part, &drive_at(device), label, "vfat");
        self.mock
            .add(
                &at(&part),
                [
                    (BLOCK, content),
                    (PARTITION, Values::new()),
                    (FILESYSTEM, closed()),
                ],
            )
            .await;
    }
    async fn locked_stick(&self, device: &str, label: &str) {
        self.plug(device, device, true).await;
        let part = format!("{device}1");
        let content = block(&part, &drive_at(device), "", "crypto_LUKS");
        let secret = values([("Label", label.into())]);
        let locked = values([("CleartextDevice", path("/"))]);
        self.mock
            .add(
                &at(&part),
                [
                    (BLOCK, content),
                    (PARTITION, Values::new()),
                    (ENCRYPTED, locked),
                    ("test", secret),
                ],
            )
            .await;
    }
    async fn pull(&self, device: &str) {
        unplug(&self.mock, device).await;
    }
    fn in_use(&self, volume: &str, in_use: bool) {
        let mut all = self.in_use.lock().unwrap();
        match in_use {
            true => all.insert(volume.to_owned()),
            false => all.remove(volume),
        };
    }
    fn deny(&self) {
        self.mock.fail(
            "org.freedesktop.UDisks2.Error.NotAuthorizedCanObtain",
            "Not authorized to perform operation",
        );
    }
    fn hold(&self) -> Box<dyn Any + Send> {
        Box::new(self.mock.hold())
    }
    fn calls(&self) -> usize {
        self.mock.calls().len()
    }
    async fn stop(&self) {
        self.mock.stop().await;
    }
    async fn start(&self) {
        self.mock.start(&self.bus).await;
    }
}

// What only the real adapter has to deal with

fn last(real: &Real) -> String {
    real.mock.calls().pop().unwrap()
}

#[tokio::test]
async fn cuts_the_power_only_where_nothing_else_loses_it() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.drives.state();
        real.stick("sdb", "PHOTOS").await;
        until(&mut state, |s| s.volume("sdb1").is_some()).await;
        real.drives.eject("sdb1").await.unwrap();
        assert_eq!(last(&real), "Drive.PowerOff");

        // Two cards in one reader.
        for device in ["sdc", "sdd"] {
            real.stick(device, "CARD").await;
            real.mock
                .set(&drive_at(device), DRIVE, "SiblingId", "reader".into())
                .await;
        }
        until(&mut state, |s| s.drives.len() == 2).await;
        // The sibling is only known after this has gone through.
        real.mock
            .set(&drive_at("sdc"), DRIVE, "Model", "Reader".into())
            .await;
        until(&mut state, |s| {
            s.drives.iter().any(|d| d.name == "SanDisk Reader")
        })
        .await;
        real.drives.eject("sdc1").await.unwrap();
        assert_eq!(last(&real), "Drive.Eject");
        assert!(state.borrow().volume("sdd1").is_some());
    })
    .await;
}

#[tokio::test]
async fn a_drive_that_stays_on_is_still_safe_to_take_out() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.drives.state();
        real.stick("sdb", "PHOTOS").await;
        until(&mut state, |s| s.volume("sdb1").is_some()).await;
        real.drives.mount("sdb1").await.unwrap();
        let gate = real.mock.hold();
        real.mock
            .fail("org.freedesktop.UDisks2.Error.Failed", "Error powering off");
        gate.open();
        real.drives.eject("sdb1").await.unwrap();
        assert_eq!(access(&state.borrow(), "sdb1"), Some(Access::Closed));
    })
    .await;
}

#[tokio::test]
async fn a_drive_without_a_format_is_there_but_has_no_volumes() {
    crate::soon(async {
        let real = Real::new().await;
        let mut state = real.drives.state();
        real.plug("sdb", "sdb", true).await;
        let now = until(&mut state, |s| !s.drives.is_empty()).await;
        assert!(now.drives[0].volumes.is_empty());
        real.drives.eject(&now.drives[0].id).await.unwrap();
        assert!(state.borrow().drives.is_empty());
    })
    .await;
}

/// All programs of a virtual screen see the drives that these folders stand for.
#[tokio::test]
async fn folders_stand_for_drives_and_two_programs_see_the_same() {
    let folder = tempfile::tempdir().unwrap();
    let [one, two] = [0, 1].map(|_| FakeDrives::following(folder.path()).unwrap());
    let (mut here, mut there) = (one.state(), two.state());
    std::fs::create_dir(folder.path().join("STICK")).unwrap();
    until(&mut here, |s| s.volume("STICK-1").is_some()).await;
    until(&mut there, |s| s.volume("STICK-1").is_some()).await;
    let place = one.mount("STICK-1").await.unwrap();
    std::fs::write(place.join("notes"), "").unwrap();
    one.eject("STICK-1").await.unwrap();
    until(&mut there, |s| s.drives.is_empty()).await;
    assert!(folder.path().join(".STICK/notes").exists());
}
