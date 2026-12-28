//! The start of every test about kept folders. It calls the folder helper the way Doma's own programs do, over the bus and as
//! amber, and after each start it looks into the previous roots: nothing that an earlier boot had may be missing.

use crate::machine::quote;
use crate::run::{kernel_parameters, log, machine, qemu_options};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use doma_inside::{Entry, Look};
use regex::Regex;
use serde_json::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, SystemTime};

pub const OLD_ROOTS: &str = "/run/doma/old-roots";
pub const HELPER: &str = "doma-folder-helper.service";
/// What prepares the kept folders while the computer starts.
pub const ON_BOOT: &str = "doma-folders-boot.service";
/// What amber gets back from the bus after a move that needs a minute.
pub const PATIENCE: Duration = Duration::from_secs(120);
/// What the kernel needs to believe the clock of the computer, see [`clock`].
pub const OWN_CLOCK: &str = "no-kvmclock";

// --- Doma's helpers

/// The command line for a call by amber. The helper is `Folders` or `Activation`.
pub fn ask(helper: &str, method: &str, signature: &str, values: &[&str]) -> String {
    let mut words = vec![
        "runuser -u amber -- busctl --system --json=short --timeout=600 call".into(),
        format!("os.doma.{helper} /os/doma/{helper} os.doma.{helper}1 {method}"),
    ];
    if !signature.is_empty() {
        words.push(quote(signature));
        words.extend(values.iter().map(|value| quote(value)));
    }
    words.join(" ")
}

fn call_helper(helper: &str, method: &str, signature: &str, values: &[&str]) -> Value {
    let answer = machine().succeed_within(ask(helper, method, signature, values), PATIENCE);
    if answer.trim().is_empty() {
        return Value::Null;
    }
    json(&answer)["data"][0].take()
}

/// Calls the folder helper. Returns what it answers, or `Null`.
pub fn call(method: &str, signature: &str, values: &[&str]) -> Value {
    call_helper("Folders", method, signature, values)
}

/// The same for the activation helper.
pub fn activation(method: &str, signature: &str, values: &[&str]) -> Value {
    call_helper("Activation", method, signature, values)
}

/// The sentence that comes back when the folder helper says no.
pub fn refused(method: &str, signature: &str, values: &[&str]) -> String {
    let command = ask("Folders", method, signature, values) + " 2>&1";
    machine().fail_within(command, PATIENCE).trim().into()
}

pub fn keep(path: &str) {
    call("Keep", "s", &[path]);
}

pub fn kept() -> Vec<String> {
    texts(&call("List", "", &[]))
}

/// What is under Cleared away, by path. The newest wins.
pub fn cleared() -> BTreeMap<String, Value> {
    let mut found = BTreeMap::new();
    for entry in list(&json(text(&call("Cleared", "s", &["~/"])))) {
        found
            .entry(text(&entry["path"]).to_owned())
            .or_insert(entry);
    }
    found
}

// --- Reading answers

/// What a program printed.
pub fn json(answer: &str) -> Value {
    serde_json::from_str(answer)
        .unwrap_or_else(|error| panic!("this isn't JSON ({error}): {answer:.2000}"))
}

pub fn text(value: &Value) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("this isn't a text: {value}"))
}

pub fn list(value: &Value) -> Vec<Value> {
    value
        .as_array()
        .unwrap_or_else(|| panic!("this isn't a list: {value}"))
        .clone()
}

pub fn texts(value: &Value) -> Vec<String> {
    list(value).iter().map(|one| text(one).to_owned()).collect()
}

// --- Explorer

/// Runs a command as amber in the home folder.
pub fn amber(command: impl AsRef<str>) -> String {
    let command = quote(command.as_ref());
    machine().succeed(format!(
        "cd /home/amber && runuser -u amber -- bash -euc {command}"
    ))
}

/// The same as a shell of its owner, with the message bus of the session.
pub fn as_owner(command: &str) -> String {
    let environment =
        "XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus";
    let command = quote(command);
    format!("runuser -u amber -- env {environment} bash -c {command}")
}

/// The result of the program behind the lock screen, and the last thing that it said.
pub fn check_password(password: &str) -> (i32, String) {
    let answer = quote(&serde_json::json!({"answer": password}).to_string());
    let command = as_owner(&format!("echo {answer} | doma-check-password"));
    let (status, said) = machine().execute(&command);
    log(&said);
    let lines: Vec<Value> = said.lines().map(json).collect();
    let last = lines.last().expect("it said nothing");
    (status, text(&last["say"]).to_owned())
}

/// Makes a folder with one of everything. The same label makes the same files.
pub fn fill(path: &str, label: &str) {
    amber(format!("fill-folder {} {}", quote(path), quote(label)));
}

/// Everything about the files in a folder, or `None` if there is no such folder.
pub fn look(folder: &str) -> Option<Look> {
    let found = machine().succeed(format!("look-at {}", quote(folder)));
    let mut found: BTreeMap<String, Option<Look>> =
        serde_json::from_str(&found).unwrap_or_else(|error| panic!("{folder}: {error}"));
    found
        .remove(folder)
        .unwrap_or_else(|| panic!("nobody looked at {folder}"))
}

/// The same for a folder that has to be there.
pub fn look_at(folder: &str) -> Look {
    look(folder).unwrap_or_else(|| panic!("there is no {folder}"))
}

/// A checksum for each folder, the same as `short` makes.
pub fn look_shortly(folders: &[String]) -> Vec<Option<String>> {
    if folders.is_empty() {
        return Vec::new();
    }
    let words: Vec<String> = folders.iter().map(|folder| quote(folder)).collect();
    let found = json(&machine().succeed(format!("look-at --short {}", words.join(" "))));
    folders
        .iter()
        .map(|folder| match &found[folder] {
            Value::String(sum) => Some(sum.clone()),
            Value::Null if found.get(folder).is_some() => None,
            other => panic!("nobody looked at {folder}: {other}"),
        })
        .collect()
}

/// What is different, one line each. A folder that was put together again has the time at which that happened, so without
/// `folder_times`, those don't count.
pub fn differences(before: &Look, after: Option<&Look>, folder_times: bool) -> Vec<String> {
    let Some(after) = after else {
        return vec!["the folder is missing".into()];
    };
    let missing = before.keys().filter(|name| !after.contains_key(*name));
    let new = after.keys().filter(|name| !before.contains_key(*name));
    let mut lines: Vec<String> = missing.map(|name| format!("{name} is missing")).collect();
    lines.extend(new.map(|name| format!("{name} is new")));
    let parts = |entry: &Entry| match serde_json::to_value(entry) {
        Ok(Value::Object(parts)) => parts,
        other => panic!("{other:?}"),
    };
    for (name, was) in before {
        let Some(now) = after.get(name).filter(|now| *now != was) else {
            continue;
        };
        let folder = was.is_folder();
        let (was, now) = (parts(was), parts(now));
        let keys: BTreeSet<&String> = was.keys().chain(now.keys()).collect();
        for key in keys {
            let ignored = key == "changed" && !folder_times && folder;
            if !ignored && was.get(key) != now.get(key) {
                let show = |value: Option<&Value>| value.map_or("nothing".into(), Value::to_string);
                lines.push(format!(
                    "{name}: {key} was {} and is {}",
                    show(was.get(key)),
                    show(now.get(key))
                ));
            }
        }
    }
    lines.sort();
    lines
}

pub fn same(before: &Look, after: Option<&Look>, what: &str) {
    must_be_same(before, after, what, true);
}

/// The same, but folders may have another time.
pub fn same_but_folder_times(before: &Look, after: Option<&Look>, what: &str) {
    must_be_same(before, after, what, false);
}

fn must_be_same(before: &Look, after: Option<&Look>, what: &str, folder_times: bool) {
    let wrong = differences(before, after, folder_times);
    let first = wrong
        .iter()
        .take(20)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        wrong.is_empty(),
        "{what}: {} differences\n{first}",
        wrong.len()
    );
}

// --- Starts

#[derive(Default)]
struct Starts {
    /// How many got as far as the system, and what the last one wrote into its root.
    count: u32,
    witness: String,
    /// Every previous root, and what was written into it while it was in use.
    previous: BTreeMap<String, String>,
}

thread_local! {
    static STARTS: RefCell<Starts> = RefCell::default();
}

/// What the last start wrote into its root.
pub fn witness() -> String {
    STARTS.with_borrow(|starts| starts.witness.clone())
}

/// The previous roots that have to be there, with what was written into each.
pub fn previous() -> BTreeMap<String, String> {
    STARTS.with_borrow(|starts| starts.previous.clone())
}

/// For a test that changes them itself.
pub fn set_previous(roots: BTreeMap<String, String>) {
    STARTS.with_borrow_mut(|starts| starts.previous = roots);
}

/// For another computer, which hasn't been started yet.
pub fn forget_starts() {
    STARTS.with_borrow_mut(|starts| {
        starts.witness.clear();
        starts.previous.clear();
    });
}

pub fn old_roots() -> BTreeMap<String, String> {
    let lines = machine().succeed(format!(
        "cd {OLD_ROOTS} && for root in *; do [ -d \"$root\" ] || continue; \
         printf \"%s\\t%s\\n\" \"$root\" \"$(cat \"$root/witness\" \"$root/home/amber/witness\" 2>/dev/null | paste -sd+)\"; done"
    ));
    let pairs = lines.lines().filter_map(|line| line.split_once('\t'));
    pairs
        .map(|(name, text)| (name.into(), text.into()))
        .collect()
}

/// Waits until the helper has done its work at the start. From then on, people can sign in.
pub fn folders_shown() {
    let state = folders_shown_or_not();
    assert!(
        state == "active",
        "the kept folders: {state}\n{}",
        journal(ON_BOOT)
    );
}

/// The same when it may have had problems. Returns the state of its unit.
pub fn folders_shown_or_not() -> String {
    let ask = format!("systemctl show -P ActiveState {ON_BOOT}");
    machine().wait_until_succeeds_within(format!("{ask} | grep -Ex 'active|failed'"), PATIENCE);
    machine().succeed(ask).trim().into()
}

/// Waits for the system, compares the previous roots with everything there ever was, and leaves a witness in this one.
/// Returns the name of the root that this start has replaced.
pub fn started() -> String {
    started_after(0)
}

/// The same when some starts in between ended before anyone could use their root, and left up to this many empty ones.
pub fn started_after(empty_roots: usize) -> String {
    folders_shown();
    let now = old_roots();
    let (previous, witness) = (previous(), witness());
    let lost: Vec<_> = previous
        .iter()
        .filter(|(name, text)| now.get(*name) != Some(text))
        .collect();
    assert!(
        lost.is_empty(),
        "previous roots have changed or are gone: {lost:?}, there are {now:?}"
    );
    let new: BTreeMap<_, _> = now
        .iter()
        .filter(|(name, _)| !previous.contains_key(*name))
        .collect();
    let used: Vec<_> = new.iter().filter(|(_, text)| !text.is_empty()).collect();
    let mut replaced = String::new();
    if witness.is_empty() {
        assert!(
            used.is_empty(),
            "roots from before the first start: {new:?}"
        );
    } else {
        let both = format!("{witness}+{witness}");
        assert!(
            used.len() == 1 && **used[0].1 == both,
            "after {witness:?}: {new:?}"
        );
        replaced.clone_from(used[0].0);
    }
    assert!(
        new.len() - used.len() <= empty_roots,
        "unexpected empty roots: {new:?}"
    );
    let named = Regex::new(r"^\d{4}-\d\d-\d\dT\d\d-\d\d-\d\dZ(-\d+)?$")
        .expect("a mistake in the expression");
    for name in new.keys() {
        assert!(named.is_match(name), "a strange name: {name}");
    }

    machine().fail("test -e /witness || test -e /home/amber/witness");
    let top = top_folders();
    assert_eq!(
        top,
        ["nix", "old-roots", "persistent", "root"],
        "beside the root"
    );
    let witness = STARTS.with_borrow_mut(|starts| {
        starts.previous = now.clone();
        starts.count += 1;
        starts.witness = format!("start {}", starts.count);
        starts.witness.clone()
    });
    machine().succeed(format!("echo {witness} > /witness"));
    amber(format!("echo {witness} > witness"));
    machine().succeed("sync");
    replaced
}

/// What is beside the root on the disk. Nothing else is mounted from there.
pub fn top_folders() -> Vec<String> {
    let listed = machine().succeed(
        "device=$(findmnt -no SOURCE --nofsroot /persistent) && mkdir -p /run/top && \
         mount -t btrfs -o ro,subvolid=5 \"$device\" /run/top && ls -1A /run/top && umount /run/top",
    );
    let mut found: Vec<String> = listed.split_whitespace().map(String::from).collect();
    found.sort();
    found
}

/// Turns the computer off and on.
pub fn restart() -> String {
    machine().shutdown();
    machine().start();
    started()
}

/// Whatever the system hadn't written to the disk by now is lost.
pub fn cut_the_power() -> String {
    cut_the_power_after(0)
}

/// See [`started_after`].
pub fn cut_the_power_after(empty_roots: usize) -> String {
    machine().crash();
    machine().start();
    started_after(empty_roots)
}

// --- Stopping halfway

pub fn journal(unit: &str) -> String {
    machine().succeed(format!("journalctl -b --no-pager -o cat -u {unit}"))
}

pub fn wait_for_line(unit: &str, line: &str) {
    let line = quote(line);
    let command = format!("journalctl -b --no-pager -o cat -u {unit} | grep -F {line}");
    machine().wait_until_succeeds_within(command, PATIENCE);
}

/// The program and its options, as the unit has them.
pub fn helper_command(unit: &str) -> String {
    let shown = machine().succeed(format!("systemctl show -P ExecStart {unit}"));
    let command = shown
        .split_once("argv[]=")
        .and_then(|(_, rest)| rest.split_once(" ;"));
    command
        .unwrap_or_else(|| panic!("{unit} starts nothing: {shown}"))
        .0
        .into()
}

/// A drop-in for a unit of the helper. Everything else in the unit stays as it is.
fn pausing(command: &str, step: &str) -> String {
    format!("[Service]\nExecStart=\nExecStart={command} --pause-at {step}\n")
}

/// The next request stops for good at this step. It is forgotten at the next start.
pub fn pause_at(step: &str) {
    let folder = format!("/run/systemd/system/{HELPER}.d");
    let text = quote(&pausing(&helper_command(HELPER), step));
    machine().succeed(format!(
        "systemctl stop {HELPER} && mkdir -p {folder} && printf %s {text} > {folder}/pause.conf && systemctl daemon-reload"
    ));
}

/// Asks the folder helper for something and waits until it has stopped at the step.
pub fn ask_and_wait(step: &str, method: &str, signature: &str, values: &[&str]) {
    pause_at(step);
    let ask = ask("Folders", method, signature, values);
    machine().succeed(format!("systemd-run --quiet --collect --unit=ask {ask}"));
    wait_for_line(HELPER, &format!("paused at {step}"));
}

/// The time at which the clock of the computer stands at each start from now on, or the right one again. Such as
/// `2020-01-01T00:00:00`.
pub fn clock(start: Option<&str>) {
    let option = start.map(|start| format!("-rtc base={start}"));
    qemu_options(option.as_deref());
    // Otherwise the kernel asks the host for the time first.
    kernel_parameters(start.map_or("", |_| OWN_CLOCK));
}

/// What happens once the computer has found the network.
pub fn find_the_time() {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH);
    machine().succeed(format!("date -s @{}", now.map_or(0, |now| now.as_secs())));
}

/// Stops at this step while the system starts, and waits until it has. `command` is what [`ON_BOOT`] starts. systemd takes
/// the drop-in from the kernel's command line, so the system itself is the real one.
pub fn pause_boot_at(step: &str, command: &str) {
    let text = BASE64_STANDARD.encode(pausing(command, step));
    kernel_parameters(&format!(
        "systemd.set_credential_binary=systemd.unit-dropin.{ON_BOOT}~pause:{text}"
    ));
    machine().start();
    wait_for_line(ON_BOOT, &format!("paused at {step}"));
    kernel_parameters("");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_different_is_said() {
        let entry = |mode: &str, changed: i64| Entry {
            mode: mode.into(),
            changed: Some(changed),
            ..Entry::default()
        };
        let before = Look::from([
            ("a".into(), entry("-rw-r--r--", 1)),
            ("b".into(), entry("drwxr-xr-x", 1)),
            ("c".into(), entry("-rw-r--r--", 1)),
        ]);
        let after = Look::from([
            ("a".into(), entry("-rwxr--r--", 2)),
            ("b".into(), entry("drwxr-xr-x", 2)),
            ("d".into(), entry("-rw-r--r--", 1)),
        ]);
        let mut expected = vec![
            "a: changed was 1 and is 2",
            r#"a: mode was "-rw-r--r--" and is "-rwxr--r--""#,
            "c is missing",
            "d is new",
        ];
        assert_eq!(differences(&before, Some(&after), false), expected);
        expected.insert(2, "b: changed was 1 and is 2");
        assert_eq!(differences(&before, Some(&after), true), expected);
        assert_eq!(differences(&before, None, true), ["the folder is missing"]);
        assert!(differences(&before, Some(&before), true).is_empty());
    }
}
