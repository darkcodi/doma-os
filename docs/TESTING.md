# Testing

How Doma is tested: which test to pick, how to drive a virtual screen, what happens on a failure, and the acceptance tests that say when a [milestone](ROADMAP.md) is done.

The names and options of the commands on this page are a [proposal](DECISIONS.md#filled-in-by-these-docs). [Status](STATUS.md) says which acceptance tests pass.

## What gets tested

**A full suite requires the owner's explicit permission, and VM tests run only for an `x.y.0` release.** These [rules for every agent](../AGENTS.md#rules-of-the-owner) apply to all examples below, including scripts and automated checks. By default run named non-VM checks and report any pending checks.

Doma OS is tested as one system: its own desktop on its own NixOS base, on virtual screens, in VMs and on the [first computers](DECISIONS.md#the-first-computers). Other desktops and other distributions are never part of a test run.

Third-party apps are tested from the outside. A few popular ones, such as Firefox and Blender, have to start and take input, and to use file dialogs and notifications if they have them. Apps made for one particular desktop aren't on the list. `vm-third-party` also sees whether Firefox still has Doma's look, by its address field. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

## Pick the cheapest test that can catch the defect

| Change | Shortest useful test |
| --- | --- |
| Layout | Show the window in any test of the app. [The layout review](#the-layout-review) does the rest |
| Colors, fonts, spacing | Reload them in a running app and compare the same window before and after. Pin fonts, locale, clock, seed and scale |
| Control Panel or a service | Test the state changes without a compositor. Simulate late replies, denied permission and lost devices. Run the same contract against the real service in a VM |
| App or shell | Reuse a warm session, [incrementally build](https://doc.rust-lang.org/cargo/reference/profiles.html) the affected package, restart it and replay the failing case |
| Compositor | Restart only the test session. Try focus, scaling, hotplug and input isolation |
| Speed and memory | Count frames, wakeups and memory on a virtual screen. Measure time and power [on real hardware](PERFORMANCE.md#how-it-is-measured) |
| System or security | Use whole systems in virtual machines for boot, login, lock, persistence, updates and rollback, with fresh [disk overlays](https://www.qemu.org/docs/master/system/images.html) over a pinned base. Boot and installation tests always start cold. [NixOS](https://nix.dev/tutorials/nixos/integration-testing-using-virtual-machines.html) puts the machines together (`nix/tests`), and what happens on them is written in Rust (`crates/machines/src/tests`) |

## Cases and fixtures

A **case** is a file with a starting point, a list of steps and what has to be true at the end, on screen and in the profile. The steps are the same actions that `doma screen` offers. A case is named after its place: `explorer.persistence` is in `tests/cases/explorer/`, and `--case explorer` runs everything in that folder.

A **fixture** is the starting point. `temporary-home`, for example, is a home folder with a folder named Sample in it, which contains Projects. Fixtures are in `tests/fixtures/`.

## The layout review

Every test of an app also looks at the layout of each window it shows, without a line of code for it. It fails as soon as something looks wrong:

```
The layout of the window "main" has mistakes. docs/TESTING.md says what to do about them.

settings.keyboard.num-lock, “Num Lock is on after the start”, and “Not active yet” lie on each other, 44 × 4 px
    at 560 × 397: 100% 125% 150% 200%
    Flaw::Covered, made at apps/settings/src/view/keyboard.rs:147
```

The harness lays the window out on trial at all scales that Control Panel offers, as large as it is, as small as it gets, and high enough for all of a page that scrolls. Then it compares the places of all controls, and the pixels that their letters touch. That is arithmetic and needs no reference picture. It says what is broken and never what is ugly.

| `Flaw` | What is wrong | What usually helps |
| --- | --- | --- |
| `Cut` | Words end at an edge, and nothing says that there is more | A part that scrolls, `.wrapped()`, or a larger `min_size` for the window |
| `Shortened` | A button, a link or a tab ends in an ellipsis, or an ellipsis is nearly all that is left of a word | `.rigid()` for words that must not give way |
| `Covered` | Two things lie on each other, because one is larger than its place | The same as for `Cut` |
| `Crowded` | Two words stand together like one | A `.gap()` |
| `Outside` | Something is out of the window, its box or its place, and no scrolling leads there | The same as for `Cut` |
| `Crooked` | The words of a row stand 1 to 3 pixels apart | The same height for the words as for the control beside them, or `.align_self(Align::Center)` for a link. `Align::Baseline` is only for a row of labels and links. A height that you set for a row with a label and a control has to be odd: a label is 16 high, a field 21 and a button 23 |
| `Ragged` | The edges of two boxes below each other miss by 2 or 3 pixels | The same padding for both |
| `Scrolls` | Something scrolls by only a few pixels, or to where there is nothing | A height that comes from its rows, or `.clip()` on what is wider than it looks |

- **See it.** `DOMA_REVIEW_PICTURES=/tmp/pictures` and an existing folder there: each finding becomes a picture with a red line around it.
- **It is meant to be so.** `.on_purpose(Flaw::Covered)` on the view, with a comment that says why. It counts for everything inside, so put it on the smallest one. What has a place of its own, such as a balloon, may cover others anyway.
- **Look at something else first.** `DOMA_REVIEW=off` turns the review off for one run.
- **A test that makes mistakes on purpose** starts with `Harness::unreviewed`. That is for the toolkit and never for an app.

It sees what the tests show, with every window at rest and every list at its beginning. A page that no test opens isn't looked at, and neither is a name that is longer than those in the tests. The rules are in `crates/toolkit/src/review`, and `crates/toolkit/tests/review.rs` has a wrong and a right window for each.

## Boot the exact change

`doma test` takes any folder or repository with a profile, turns it into a [snapshot](PROFILES.md#snapshots) and runs a case against it. Local edits and new files you select are included without staging, committing or pushing them.

```sh
doma test ./profiles/amber/doma.toml --source . --watch --screen --case explorer
doma test ./profiles/amber --source . --vm --case kept
doma test https://example.org/amber/doma.toml --vm --case sign-in
```

- `--source .` takes the Doma build from this folder, including edits you haven't committed. Without it, the build named in the profile is used.
- `--screen` uses a warm virtual screen, for edits to your own interface code.
- `--vm` uses a clean VM, for anything about booting or persistence.
- `--host thinkpad` tests the setup of one computer in a profile that [holds several](PROFILES.md#one-setup-for-one-computer). Without it, only what they have in common counts.
- `--watch` takes a new snapshot after each change, reuses builds and reruns the affected cases.

Each run returns a run ID, a snapshot ID and a screen you can inspect. Two revisions can run side by side with identical fixtures. Doma then reports what differs in the picture, in the controls and in the profile.

## Virtual screens

A virtual screen is a complete Doma session without a monitor. Tests and agents find controls by name, act on them and check the result. This example keeps a folder named Sample and looks at its child, Projects:

```sh
doma screen create explorer-test --fixture temporary-home --size 1440x900
doma screen run explorer-test --wait-ready -- explorer
doma screen tree explorer-test
doma screen click explorer-test --role folder --name Sample --button right
doma screen click explorer-test --id explorer.keep-after-restart
doma screen wait explorer-test --id explorer.persistence --value persistent --timeout 10s
doma screen open explorer-test --role folder --name Sample
doma screen click explorer-test --role folder --name Projects
doma screen wait explorer-test --id explorer.persistence --value inherited --timeout 10s
doma screen capture explorer-test --window explorer --out result.png
doma screen diff explorer-test --profile
doma screen destroy explorer-test
```

The name of an app means its active window, `desktop@DP-1` the wallpaper on this display, and `explorer.persistence` belongs to the folder selected there. Anything else would be ambiguous once a second folder is open.

The command is a client of a versioned local API and prints JSON. An optional MCP adapter offers the same API to agents as a tool.

- **Reading.** Every control has a stable ID, role, name, bounds, focus, state and list of actions. Third-party apps that offer none of this are handled by pixels and virtual input.
- **Acting.** A control can be used by name, or by real pointer and keyboard input that has to hit the right spot, including typing, scrolling and dragging.
- **Waiting.** Every wait is for a control or a frame and has a deadline. A target that is ambiguous or out of date is refused.
- **Leaving it alone.** `doma screen leave-alone NAME 5` lets five minutes pass at once in which [nobody is there](ARCHITECTURE.md#when-nobody-is-there). On a virtual screen that never happens by itself.
- **A laptop.** A virtual screen has no battery, unless there is a file `~/.local/state/doma/laptop`. An empty one is a ThinkPad with two batteries at 62%, and JSON in it changes that: `{"percent": 5, "minutes": 14}` lets the message come that it is nearly empty, and `{"plugged-in": true}` takes it away. All programs of the screen follow it, see `crates/platform/src/power/pretended.rs`. How fast the computer would be is in the file `speed` beside it. `DOMA_LOW_BATTERY_SECONDS=5` in the environment of a session makes the minute to answer shorter. It can't sleep, and it has no lid: `services/session-manager/tests/power` tries both with a made-up logind.
- **Apps in rooms.** An app from outside Doma runs [in a room](APP_ISOLATION_DESIGN.md) there, too, and a virtual screen counts as a new computer. So such an app asks at its first start. The question is the window `ask`, with buttons such as `ask.start`, `ask.this`, `ask.allow` and `ask.deny`. They can be used after 0.7 seconds, so wait until the button is enabled. The answers are in the home folder of the screen, in `~/.local/state/doma/permissions`.
- **Doma Keys.** `doma-fake keys` answers with the entries of the approved pictures, and `doma-fake keys-wish lock` lets something happen. `doma-fake keys-real` is the real service with an empty vault, and the real guard asks. It has nobody who signs in, so `doma-fake keys-wish 'sign-in amber'` opens it again after a lock. No part of Doma is in a system there, so the guard names whatever is around a program, and also asks about what you type.
- **Protected files.** The guard of a virtual screen is the real one, but without root it stops nobody. `doma-fake guard-wish open ~/.ssh/id_ed25519` is a program that asks first and does as it is told: it prints the file, or it is refused, and everything after that is as on a real computer. `doma-fake guard-wish wait ssh-keys` ends once a new `~/.ssh` is protected, which takes a few milliseconds. The name of the program counts, so the cases copy it to where a build script would be. They are in `tests/cases/protected-files`, and `notifications/refused.toml` has the balloon.
- **Root in Terminal.** Nobody is root on a virtual screen. A file `doma-proc/4711/status` in its runtime folder (`XDG_RUNTIME_DIR`) goes before that of the kernel for the process 4711, and `Uid: 0 0 0 0` in it makes a root of it for Terminal. `doma-proc/self/uid_map` with `0 0 4294967295` has to be there, too, because a virtual screen is a namespace, whose root is nobody.
- **Sounds.** A virtual screen has none. What would be heard is in `~/.local/state/doma/sounds`, one line for each: `question 100%`.
- **Something to point with.** To Mouse Properties, a virtual screen is a ThinkPad with a touchpad and a TrackPoint. JSON in the file `~/.local/state/doma/pointing` changes that: `{"touchpad": false, "trackpoint": false, "mouse": true}` pulls both out and plugs a mouse in. The real devices of `compositor/tests/vm/touchpad.rs` are for what the compositor does with them.
- **Finished programs.** With `--build`, a virtual screen runs them, too. They have no stand-ins and believe no variable for tests. So Doma Keys isn't there, and Device Manager and Mouse Properties show no devices. A case about those needs a build of `tests/stage.sh`.
- **Docking.** The step `set-displays` plugs displays in and out. After it, a case can ask with `places` whether somebody can get at every window, whether the taskbar is on a display, and whether nothing but the lock screen shows while it is locked. `keep = "docked"` remembers where the windows are, and `same-as = "docked"` wants them there again. The case `session.docking` goes through all of it, and `a_closed_lid_leaves_the_other_displays_as_they_are` in `compositor/tests/drm.rs` closes a lid in the small virtual machine.
- **Checking.** An action returns the controls and the frame that changed. Pictures of a window, region or screen are made on request. A good test checks both what is on screen and what is in the profile.
- **Running several steps.** One request can hold a sequence of actions, waits and checks. It stops at the first failure, returns that step with its controls and a cropped picture, and leaves the session open.

How controls describe themselves is part of [building the toolkit](DECISIONS.md#what-the-toolkit-is-built-from). For third-party apps, [AT-SPI](https://gnome.pages.gitlab.gnome.org/gtk/atspi2/index.html) is [being evaluated](DECISIONS.md#to-evaluate).

## Mail

`tests/queue.sh cargo test -p doma-mail-core -p doma-mail` checks Gmail replies on private connections, IDLE notices, the five-minute check on a test clock, Undo across folders, a keyring of the test's own, recipient edits and drafts after a restart, and the windows at each scale. It also checks temporary attachment permissions and runs the real renderer with hostile HTML. The isolation test checks that the process loses inherited handles, files, sockets and the ability to start programs. The case `mail.start-menu` opens the first account dialog in a fresh home. None of these needs an account or sends mail to Google.

The Mail harness checks the picture host list, per-account choices, cancellation, progress and retrying only failed pictures with a stand-in for downloads. The tests named `picture_cache` count requests across visits and check offline restarts, expiry, damage, eviction and account removal. The renderer tests use real isolated processes. The profile tests keep the old offline formatting list separate from the permission to contact picture hosts.

`tests/queue.sh cargo test -p doma-mail --lib -- tests::search:: search_cancels_pending_logos` tries the search controls with a private index, an offline inbox and delayed answers. It checks the account, folder and message that receive an action, restores the inbox scroll position, and detects any unexpected request for a message, picture or sender logo. The Mail core tests cover the spelling rules, exact phrases, interrupted downloads and changes to the set of messages.

The tests selected by `tests/queue.sh cargo test -p doma-mail --lib logos_` use a stand-in for the directory. They check the account choice, visible Inbox rows, cancellation, domain handling, placeholders and private cache files without contacting a sender or logo provider.

## Remote Rust builds

In the development shell, check the engine, launcher and windows on a computer with Bubblewrap and unprivileged user namespaces. The commands inside the parentheses build locally even if you've paired the computer. The connection tests use private homes, their own keys and loopback.

```sh
(
    set -e
    export DOMA_BUILD_LOCAL=1
    tests/queue.sh cargo build -p doma-build-worker -p doma-build-server
    export DOMA_BUILD_WORKER="${CARGO_TARGET_DIR:-$PWD/target}/debug/doma-build-worker"
    tests/queue.sh cargo test -p doma-build-engine -p doma-build-worker --lib --test build
    tests/queue.sh cargo test -p doma-build-worker --test build -- --ignored ordinary_tests_measure_each_case
    tests/queue.sh cargo test -p doma-builds -p doma-build-server
    tests/queue.sh cargo test -p doma-build-server --test transport -- --ignored
    tests/queue.sh cargo test -p doma-builds --test window -- --ignored
    tests/queue.sh cargo test -p doma-dev --test remote -- --ignored
)
```

The last three try a real build, concurrent worktrees, cancellation from the monitor and a sandboxed task. The private server case runs a local build, run and test through one Unix socket, checks for one report per invocation and counts zero bytes of network transfer. The worker tests check that network and device permissions stay with the selected job. The Doma checkout case needs downloaded public dependencies. The task and individual test times need `cargo-nextest`.

The cases `builds.settings` and `taskbar.folders` check the initial off state and the way in through Programs. The window harness checks address entry and required pairing codes. The check `tests/queue.sh nix build --no-link .#checks.x86_64-linux.build-server` exercises the installed launcher and the PC's tools. A loopback run can't check a Tailscale connection between two real computers.

The named `live_usage` tests in `doma-build-engine` and `doma-build-server` check readings, totals and the paired connection on the configured build server. The additional test for a silent job starts Bubblewrap itself. Where a second sandbox cannot start inside the first, have the build server return the test program and run that one case on a computer with Bubblewrap. It uses a private process list and needs no nested Cargo command. Set `test_program` to the executable path reported for `doma_build_engine` by the first command.

```sh
tests/queue.sh cargo test -p doma-build-engine --lib --no-run --message-format=json
tests/queue.sh "$test_program" --ignored --exact process::tests::live_usage_reaches_the_server_during_a_silent_job_and_ends_on_cancel
```

## Testing an app archive

Use the clean candidate commit and Bash variables from [Preparing the programs](DEVELOPMENT.md#preparing-the-programs). Have the locked Nix inputs and tools in the local store first. A complete list works the same way for a patch and an installer release. No upload or desktop switch is needed.

**Assemble the programs offline.** `out` is for the upload and contains the list and only new archives. Put a copy in a separate directory and supply every earlier archive the list still names. Set `archive_cache` to the folder with those saved files, if needed.

```sh
set -euo pipefail
[[ $(git rev-parse HEAD) == "$candidate" && -z $(git status --porcelain) ]]
"$tools/doma-programs" verify nix/archives.json "$previous" "$out"
stage="$work/offline"
mkdir "$stage"
cp "$out"/* "$stage/"
while IFS= read -r archive; do
  if [[ ! -f "$stage/$archive" ]]; then
    cp "$archive_cache/$archive" "$stage/"
  fi
done < <(jq -r '.programs[].archive' nix/archives.json)
tests/queue.sh nix build --offline --out-link "$work/checked" --impure \
  --file nix/checks/local-archives.nix --argstr directory "$stage" --arg keep true
build=$(readlink -f "$work/checked/desktop")
cmp nix/archives.json "$build/share/doma/archives.json"
```

The check requires the committed list, verifies every archive and seeds the same store paths that a download would use. It exercises the desktop selected by a profile, the generators, firmware and individual programs. Keep `$work/checked` in place so garbage collection cannot remove those inputs during later checks. A different commit needs a fresh check. Stop if the assembly plan wants to compile a Doma program.

**Before publication**, the [authorized release checks](DEVELOPMENT.md#preparing-a-release-locally) use those same store paths. The test desktops use the pinned executables. Test drivers, the deliberately breakable boot menu, compiler checks and workspace tests keep their own builds.

**Try the assembled Calculator.** The executable hash in the list covers the bytes before Nix sets the Linux loader and library paths. Check that the desktop links to the checked result. Run the actual Start menu, arithmetic and clipboard case on a [virtual screen](#virtual-screens). It also checks that Calculator comes to rest. Use a short, private runtime path and working Bubblewrap.

```sh
[[ "$build/bin/doma-calculator" -ef "$work/checked/programs/doma-calculator/bin/doma-calculator" ]]
(
  scratch=$(mktemp -d /tmp/doma-screen.XXXXXXXX)
  trap 'rm -rf -- "$scratch"' EXIT
  mkdir -m 700 "$scratch"/{home,run,state}
  bwrap --unshare-all --ro-bind / / --proc /proc --dev /dev -- "$(command -v bwrap)" --version
  env -i PATH="$build/bin:$PATH" HOME="$scratch/home" XDG_RUNTIME_DIR="$scratch/run" \
    DOMA_STATE="$scratch/state" "$build/bin/doma" test --screen --build "$build" \
    --tests "$PWD" --case calculator.sum --keep none
)
```

For Mail check `doma-mail` and run `mail.start-menu` in the same way. For a later patch, compare its complete list with the previous one. Every unchanged binary keeps the exact earlier entry and adds no file to the upload. Each list must still name every program required by that version.

`tests/queue.sh nix build --no-link .#checks.x86_64-linux.program-archives` checks incompatible programs, bad sizes and hashes, extra members and links with a small fixture. The virtual screen exercises the assembled app. Neither test replaces the [release checks](DEVELOPMENT.md#preparing-a-release-locally).

## Tests in virtual machines

They are for what only a whole system that has started can show: the firmware and the menu before the start, the disk before and after a restart, real services and passwords, and one version of Doma that takes over from another. Everything else has a cheaper test above.

**They run only for an `x.y.0` release, [once the owner says to release it](../AGENTS.md#rules-of-the-owner):** all of them, three at a time, on the exact commit. A patch is released without them. `check-release` starts the next one as soon as one ends (`nix/side-by-side.sh`). If the owner allows one at another time, it runs alone, because its time only counts then.

**Each of them takes less than a minute on a PC that has nothing else to do.** Only `vm-install` takes longer, because an installer has to work out a system and copy it. The owner [decided that](DECISIONS.md#the-product) on 31 December 2026. So a test:

- **Starts each machine at most three times,** counting restarts and power cuts. A start takes about 10 seconds. The program with the tests fails at the fourth.
- **Builds no system inside of a machine.** The finished version is on its disk already, and no test has a computer build its own next one.
- **Goes one way, and tries the one mistake that would hurt most.** It sets a state directly where it can, instead of living through what leads there.
- **Waits for what happens,** and never for a fixed time.

After five minutes, a test counts as stuck. That leaves room for a busy computer, where a start can take ten times as long.

## What a check runs

[`doma dev check`](DEVELOPMENT.md#from-a-failing-case-to-a-commit) picks tests by what changed, using [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html), [nextest filters](https://nexte.st/docs/filtersets/) and a map for everything Cargo can't see: assets, messages between programs, schemas and Nix modules.

1. The test that failed last time
2. Tests of everything that uses the changed code
3. More, if a lock file or a shared contract changed
4. The full suite, if something changed that isn't on the map and the owner explicitly permits the run

Check what a command can start before running it. If it can select a full suite or VM tests without permission, run the relevant named non-VM checks directly instead.

## When a test fails

You get the first failure you can act on, as JSON: source location, expected and actual values, build ID and the command to replay it.

The rest goes into a **replay bundle**: the snapshot and source edits, architecture, case and fixture, plus the full logs, input events, controls and picture differences. Anyone with the bundle can run the same failure, even after your workspace has moved on.

```sh
doma replay ./amber-failure.doma
```

- Runs are private by default. Review code, logs and screenshots before you share a bundle, as a file or by URL.
- If a retry passes, the first failure stays on record.
- A changed reference picture always needs a person to approve it.

## Acceptance tests

Each test belongs to a [milestone](ROADMAP.md) and stays in the suite once it passes.

1. **Two agents, one owner.** Run two agents at once while the owner types. Each agent sees only its own session. The owner's focus, pointer and clipboard don't change. Taking over blocks new agent input immediately.
2. **Kept and temporary.** Keep one folder with files in it and leave a second one temporary. Restart the test VM. The first folder is complete and the second is gone.
3. **Rebuild from Git.** Change the wallpaper, install an app and push from **Your changes**. Boot a clean VM from that commit without copying the home folder. Both changes are there. Personal files need a backup and accounts may need a sign-in.
4. **One shared window.** Share one window, then revoke access. Other windows stay private, and both pictures and control updates stop.
5. **One profile, two sources.** Read the same multi-file profile from a folder and from a repository. Apps, shortcuts and wallpaper match, and so does the snapshot ID.
6. **Someone else's failure.** Send a failing test to a second agent as a bundle, after the original workspace has changed. Include a new file Git doesn't track. The snapshot ID and the failure are the same, and the original Git index is unchanged.
7. **A branch that moved.** Advance a branch after reviewing it. Activation uses the reviewed snapshot. A missing asset, or an import outside the profile root, stops the import before anything on the host changes.
8. **Install offline.** Boot the offline image in a clean VM with no network adapter and no shared Nix store. Try Doma and confirm the disk is untouched. Install, eject the image and restart. The pinned app versions, services and wallpaper are right. `nix build .#checks.x86_64-linux.vm-install` does this with a small desktop, an encrypted disk and drives that are only files. It leaves out Try Doma. Its image takes about 5 GB in the Nix store. It takes minutes, because Nix works out a system in it, and may run for twenty
9. **Install lightweight.** Repeat with the lightweight image. Interrupt a download and confirm the destination disk is untouched. Resume, install and compare with the offline installation of the same snapshot.
10. **Late results.** Save two edits quickly and make the older build finish last. Its frame and results never replace the newer ones. Break compilation: the previous frame can't pass.
11. **Edit after passing.** Edit a selected file after a run has passed. `commit` runs the checks again for the new tree, leaves out an unrelated staged edit and preserves the owner's index.
12. **Fine alone, broken together.** Make two branches that pass on their own and fail together. The merge is blocked, with a failure of the combined tree that can be replayed.
13. **Only a color.** Change one color of Doma's look. A new frame appears without compiling Rust, rebuilding the system or booting a VM. Then change the shared profile schema, and the tests of every affected app run.

### Proposed additions

These cover promises that tests 1 to 13 leave unproven.

14. **Bad update.** Activate an update whose desktop doesn't start. After a few attempts the earlier version boots by itself. The profile still holds the newer revision, and Doma shows the two side by side.
15. **Back past a kept folder.** Keep a folder, then boot the version from before. The folder and its files are still there.
16. **Power cut.** Cut the power at every step of **Keep after restart**. Every file is complete afterwards, in the kept folder or in the previous root. `services/folder-helper/tests/crash.rs` does that, and `vm-power-cut` cuts the power of a whole system at the most dangerous step.
17. **A display you can't see.** Apply a layout that leaves no visible display and touch nothing. The previous layout returns.
18. This one was about sharing, which Doma no longer has. The number stays free, so that the others keep theirs.
19. **Hostile repository.** Somebody has changed the repository: the profile adds a package cache, opens a network port and binds a shortcut to a shell command. Look at it from a new computer. Nothing runs. The review lists all three first, and nothing is activated until you choose **Restore**.
20. **Secrets on a new computer.** Install on a clean VM from a profile repository, with the recovery key. Secrets decrypt. Install again without the key: Doma still works and asks for a sign-in.
21. **Locked stays locked.** Stop the lock screen program while the session is locked. The session stays covered until someone signs in.
22. **There and back.** Commit a wallpaper, an app and a service as three versions, then change one more setting without committing it. In History, go to the first version and return, without a restart. The desktop matches the version at every stop. At the end the uncommitted change is back, and a folder kept in the last version was there the whole time.
23. **A new desktop under open windows.** Open Explorer, and a third-party app with unsaved text in it. Update Doma's desktop, then go back to the version before. Both windows stay open in their place, and the text is still there. Repeat with the screen locked: the session stays covered throughout. The version before is [the last release](DEVELOPMENT.md#release-pages) with its finished programs, because two copies of the same version understand each other in any case.
24. **Nothing at rest.** Open a few windows and touch nothing for a minute. No frame is drawn except for the clock, no part of Doma wakes up by itself, and CPU and memory stay within their [budgets](PERFORMANCE.md#budgets).
25. **Smooth while building.** Turn on a service and install an app. While one is built and the other downloaded, type, scroll and move windows. Every frame stays within its budget.
26. **No creep.** Open, use and close every app a thousand times. Memory, threads and open files end where they began.
27. This one was about previews, which Doma no longer has. The number stays free.
28. **Everything comes back.** Start with a computer that has an included folder, an SSH key and a Wi-Fi password that are included and encrypted, and a file that isn't included. Commit and push. Install a clean VM from the repository with the recovery key. Apps, settings, the folder and both secrets are there, and the last file isn't. The whole history is there, too.
29. **One setup, one computer.** Install a computer from a repository that another one uses. It has the name, the apps and the settings of that one, its own hardware, and nobody stands beside it. The recovery key opens the secrets, and the key of the one before opens nothing any more. The one before can't push, and gets nothing that isn't meant for it.
30. **Files that follow you.** Include a text file and an encrypted credentials file, commit and push. Install a computer from the repository. Both files are there. The repository holds the text as it is, and nobody can read the credentials in it.
31. **An app at once, or not at all.** Install an app whose files are on the disk already. It can be opened within its [budget](PERFORMANCE.md#budgets), and the same system runs as before. Do it again and cut the power, at another moment each time. After the start, all apps from before are there and complete, with or without the new one, and it comes after the sign-in. A computer that is installed from the commit gets the very same set of apps.
32. **Each commit starts.** Commit an app, a wallpaper and a service as three versions, so that two of them share a system. Choose each one in the [menu before the start](DESIGN.md#before-the-start). After signing in, the system, the app, the wallpaper and the service are those of that version, and it is a visit. Start without a choice: it leads to where the computer was left. Then remove the app without committing it, start another version and come back. The change is still there.
33. **Apps that ask.** Take a computer with an app from before there was isolation, update it, and install a second app. The first one goes on as it was. The second one asks at its first start, and nothing of it runs before. It opens a file by itself and has to wait for the answer. An address, a device at home, a program and a link are questions, too. After a no it gets an error, and nobody asks again, also after a restart. Then allow it everything, and it works as on any other computer.
