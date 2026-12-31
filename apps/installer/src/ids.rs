//! The name of every control. Tests, agents and screen readers find it by these.

pub const WINDOW: &str = "installer";

pub const STATUS: &str = "installer.status";
pub const BACK: &str = "installer.back";
pub const NEXT: &str = "installer.next";
pub const CANCEL: &str = "installer.cancel";
pub const NOTICE: &str = "installer.notice";
pub const NOTICE_SHOW: &str = "installer.notice.show";
/// `installer.step.hardware` and so on: [`step`].
pub const STEPS: &str = "installer.steps";

pub const SOURCE_DRIVE: &str = "installer.source.drive";
pub const SOURCE_REPOSITORY: &str = "installer.source.repository";
/// Why the drive can't be read, and the button that reads it again.
pub const SOURCE_PROBLEM: &str = "installer.source.problem";
pub const SOURCE_AGAIN: &str = "installer.source.again";

/// `installer.keyboard.words` and `installer.keyboard.list` belong to `doma_layouts::Chooser`.
pub const KEYBOARD: &str = "installer.keyboard";
pub const KEYBOARD_WORDS: &str = "installer.keyboard.words";
pub const KEYBOARD_LIST: &str = "installer.keyboard.list";
pub const KEYBOARD_TRY: &str = "installer.keyboard.try";
pub const KEYBOARD_NOTE: &str = "installer.keyboard.note";

pub const NETWORK_LIST: &str = "installer.network.list";
pub const NETWORK_STATE: &str = "installer.network.state";
pub const NETWORK_PASSWORD: &str = "installer.network.password";
pub const NETWORK_JOIN: &str = "installer.network.join";
pub const NETWORK_LOOK: &str = "installer.network.look";
pub const NETWORK_SHOW: &str = "installer.network.show";

pub const REPOSITORY_ADDRESS: &str = "installer.repository.address";
pub const REPOSITORY_WORDS: &str = "installer.repository.words";
pub const REPOSITORY_KEYS: &str = "installer.repository.keys";
pub const REPOSITORY_BRING: &str = "installer.repository.bring-keys";
pub const REPOSITORY_KEY: &str = "installer.repository.key";
pub const REPOSITORY_COPY_KEY: &str = "installer.repository.copy-key";
pub const REPOSITORY_CONNECT: &str = "installer.repository.connect";
pub const REPOSITORY_STATE: &str = "installer.repository.state";
pub const REPOSITORY_VERSIONS: &str = "installer.repository.versions";
pub const REPOSITORY_PUSH: &str = "installer.repository.push";

pub const COMPUTER_NEW: &str = "installer.computer.new";
pub const COMPUTER_REPLACE: &str = "installer.computer.replace";
pub const COMPUTER_NAME: &str = "installer.computer.name";
pub const COMPUTER_NAME_PROBLEM: &str = "installer.computer.name-problem";
pub const COMPUTER_PLACE: &str = "installer.computer.place";
pub const COMPUTER_APPS: &str = "installer.computer.apps";

pub const ZONE_FIND: &str = "installer.zone.find";
pub const ZONE_LIST: &str = "installer.zone.list";
pub const ZONE_PLACE: &str = "installer.zone.place";

pub const ACCOUNT_FULL_NAME: &str = "installer.account.full-name";
pub const ACCOUNT_LOGIN: &str = "installer.account.login";
pub const ACCOUNT_LOGIN_PROBLEM: &str = "installer.account.login-problem";
pub const ACCOUNT_PASSWORD: &str = "installer.account.password";
pub const ACCOUNT_REPEAT: &str = "installer.account.repeat";
pub const ACCOUNT_PASSWORD_PROBLEM: &str = "installer.account.password-problem";

pub const HARDWARE_LIST: &str = "installer.hardware.list";
pub const HARDWARE_AGAIN: &str = "installer.hardware.again";

pub const DRIVE_STATE: &str = "installer.drive.state";
pub const DRIVE_PROGRESS: &str = "installer.drive.progress";
pub const DRIVE_AGAIN: &str = "installer.drive.again";
pub const SECRETS_KEY: &str = "installer.secrets.recovery-key";
pub const SECRETS_OPEN: &str = "installer.secrets.open";
pub const SECRETS_STATE: &str = "installer.secrets.state";

pub const DISK_LIST: &str = "installer.disk.list";
pub const DISK_AGAIN: &str = "installer.disk.again";
pub const DISK_NOW: &str = "installer.disk.now";
pub const DISK_PLAN: &str = "installer.disk.plan";

pub const CONFIRM_SUMMARY: &str = "installer.confirm.summary";
/// Which version goes to the owner's repository.
pub const CONFIRM_PUSH: &str = "installer.confirm.push";
pub const CONFIRM_ENCRYPT: &str = "installer.confirm.encrypt";
pub const CONFIRM_PASSPHRASE: &str = "installer.confirm.passphrase";
pub const CONFIRM_REPEAT: &str = "installer.confirm.repeat";
pub const CONFIRM_PROBLEM: &str = "installer.confirm.problem";
pub const CONFIRM_INSTALL: &str = "installer.confirm.install";

pub const PROGRESS: &str = "installer.progress";
pub const PROGRESS_BAR: &str = "installer.progress.bar";
pub const DETAILS_SHOW: &str = "installer.details.show";
pub const DETAILS: &str = "installer.details";
pub const DETAILS_COPY: &str = "installer.details.copy";
pub const RETRY: &str = "installer.retry";
pub const OTHER_DISK: &str = "installer.other-disk";
pub const RESTART: &str = "installer.restart";
pub const LOCKED: &str = "installer.locked";
pub const NOTES: &str = "installer.notes";

pub const QUESTION: &str = "installer.question";
pub const QUESTION_YES: &str = "installer.question.yes";
pub const QUESTION_NO: &str = "installer.question.no";

pub fn step(key: &str) -> String {
    format!("installer.step.{key}")
}
/// A Wi-Fi network by its ID.
pub fn network(id: &str) -> String {
    format!("installer.network.item.{id}")
}
/// A version by its commit.
pub fn version(id: &str) -> String {
    format!("installer.version.{id}")
}
/// A computer that is already in the profile.
pub fn computer(name: &str) -> String {
    format!("installer.computer.known.{name}")
}
/// The tick box of an app, by its name in nixpkgs.
pub fn app(name: &str) -> String {
    format!("installer.app.{name}")
}
pub fn hardware(key: &str) -> String {
    format!("installer.hardware.{key}")
}
/// A disk by its place in the list, because its path is long and says little.
pub fn disk(place: usize) -> String {
    format!("installer.disk.{}", place + 1)
}
