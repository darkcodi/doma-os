# Development

How a change to Doma gets from a failing case to a verified commit. People and coding agents use the same loop, and the owner keeps working while agents run.

The command is a thin Rust program over Git, Cargo and Nix, made to work the same on your computer and in CI. Its names and options are a [proposal](DECISIONS.md#filled-in-by-these-docs).

## What you need

A Linux computer with [Nix](https://nixos.org/), and KVM for tests in a VM. The distribution doesn't matter, because Doma never runs on it directly. It runs headless, in a window or in a VM. This is only a workbench: outside development, Doma's desktop runs on Doma OS and nowhere else.

**On NixOS, and so on Doma itself,** the tests that start a whole session look for programs in `/usr/bin`, where there are none. Run them in a bubblewrap that has them there (`--ro-bind <a buildEnv with the programs>/bin /usr/bin`), as `nix/package.nix` does for its own tests.

## The commands

| Command | What it does | Described in |
| --- | --- | --- |
| `doma dev` | Takes one change from a failing case to a commit | This page |
| `doma profile` | Shows, checks and changes a profile, as the GUI does | [Profiles](PROFILES.md#how-doma-edits-a-profile) |
| `doma include`, `doma exclude` | Puts files into the repository, encrypted if you like, or takes them out | [Profiles](PROFILES.md#files-in-your-repository) |
| `doma test` | Boots a profile and a Doma build together and runs a case | [Testing](TESTING.md#boot-the-exact-change) |
| `doma screen` | Opens a virtual screen, reads it and acts on it | [Testing](TESTING.md#virtual-screens) |
| `doma replay` | Runs a recorded failure again | [Testing](TESTING.md#when-a-test-fails) |
| `doma-build-server` | Connects two Doma computers and shows the results of Rust builds and tests | [Building Rust on another computer](#building-rust-on-another-computer) |

## Building Rust on another computer

**On one computer**, open **Control Panel > System and maintenance > Build server**. Turn on **Enable build server**. The first time, **Use the local build server on this computer** is selected. This gives Cargo commands from your terminal, editor or coding agent the same queue, cache and Build Monitor reports as remote jobs. It opens no network port. Choose **Run Cargo normally on this computer** to bypass the server for your own builds.

**With Doma on two computers**, keep the files on the laptop and compile on the PC. This works for Doma itself and for other Rust projects.

1. On the PC enable **Build server** and **Allow other computers to build and run tests here**. The first start can take a while as Doma downloads the compiler, libraries and tools. Stay signed in on the PC.
2. For [Tailscale](DESIGN.md#tailscale), sign in to the same account on both computers. On the PC turn on **Let the other devices connect to this computer**. Find the PC's Tailscale IP address.
3. On the PC choose **Get a code**. On the laptop enable **Build server** and choose **Add remote build server…**. Enter the PC's Tailscale address and the **One-time code**, then choose **Connect**.

![Add remote build server with a Tailscale address in the IP address field](images/builds/address.png)

On a network without Tailscale, let the laptop reach TCP port 42173 on the PC. Use the PC's local IP address and the code. On every network the code works once, for ten minutes. [What each computer can see](SECURITY.md#the-build-server).

**Try it.** In a Rust project on the laptop, run `cargo build`. Open [Build Monitor](DESIGN.md#build-monitor) on either computer and select the run. Change one source file and build again. Look under **Transfers** to see what the PC already had.

**To install your edits to Doma**, choose [**Folder** in System Properties](INSTALLER.md#where-doma-comes-from). In Doma Update, choose **Look again** and then **Install**. Tracked edits and deletions in that folder count, even before a commit. With a local or paired build server selected, **Install from a folder** appears in Build Monitor when the computer needs programs. A second edit can reuse the server's work. Doma uses lighter optimization for its own programs on this route, so they may run slower.

Use a [computer you trust](SECURITY.md#the-build-server) with the same processor architecture and compatible Doma packaging. The installed server checks the workspace manifests, dependency locks and toolchain. A new dependency or changed recipe can require updating the server first. If the server is unavailable, unpaired or incompatible, fix the problem and retry the update. Doma won't switch to compiling on the laptop by itself. Turning Build server off or choosing **Run Cargo normally on this computer** restores the usual Folder build.

| On the laptop | Where the work happens |
| --- | --- |
| `cargo build`, also with `--release` | The PC builds. The requested outputs come back to the usual target folder, including one you name with `--target-dir` |
| `cargo check`, `cargo clippy` | The PC checks the project. The messages point to files on the laptop |
| `cargo test` | The server uses nextest for individual timings, including parallel tests, and Cargo for enabled documentation tests. Both appear in one report. With `--no-run` the test programs come back instead |
| `cargo nextest run` | The PC runs the tests and reports individual times, also for tests that run together |
| `cargo run` | The PC builds the program. It runs on the laptop with the arguments you gave it |

**Test compatibility.** The build log identifies nextest when used automatically. Each case runs in its own process. Doma preserves package, feature, target and name selection and never retries a failed case. Explicit `cargo nextest run` keeps your nextest configuration. Ordinary `cargo test` uses Cargo directly for custom harnesses, explicit target triples, JSON diagnostics, `--doc`, `--nocapture`, `--test-threads` and other options the adapter cannot translate. If nextest is missing, the server tells you and uses Cargo. Stable Cargo may give a time for the suite only.

**Run related tests together.** The build server reserves a worktree until it returns the results, even if the next command uses another target folder. Send one command at a time per worktree. When the package, features, environment and requested outputs match, give the test harness all the full test names together.

```sh
tests/queue.sh cargo test -p doma-build-server --lib -- --exact \
    client::tests::queued_local_build_refreshes_the_whole_worktree \
    client::tests::queued_remote_build_refreshes_the_whole_worktree
```

Check that both names appear in the results. Filters apply to every selected test program. Keep checks with separate results, different settings or a required order in separate commands. Wait for a command to finish before starting one that needs its output.

**Worktrees and agents.** There is no need to commit or push. Each worktree sends its current files, including staged and unstaged edits and new files that Git doesn't ignore. For example, give Codex and Claude separate worktrees. The PC builds [several worktrees at once](ARCHITECTURE.md#rust-builds). For `doma dev check`, the [selected tree](#commit-what-was-tested) still decides which edits count. Keep a working development environment on the laptop for `cargo metadata`, `cargo fmt` and the dependencies that `doma dev` fetches locally. Nix builds of the system stay separate.

**When several worktrees are new.** Submit each job as soon as it is ready. The local and remote build servers can [prepare dependencies once](ARCHITECTURE.md#rust-builds) for worktrees of the same project. This works even with different packages or test filters. Each worktree builds its own changes and runs its own tests. Keep the compiler, linker, features and flags alike where the checks allow it. Warm or unrelated jobs can keep going while the first worktree prepares dependencies.

With Cargo 1.100 or later, ordinary development builds, tests, checks and Clippy can reuse Cargo's finished dependencies. Release builds, custom profiles, explicit targets and custom Cargo configuration keep the usual private build. Cargo reports reused units as fresh and skips the compiler for them.

**Different projects on the same build server** can also reuse the compiler's work on individual libraries. For example, two `cargo check` jobs can share a dependency's metadata even when the projects have different lockfiles. Changing that dependency's version or features can mean another compilation. Clippy can use the same cache for dependencies and still checks your code. The compiler cache counters in Build Monitor count only calls to `sccache`.

**If it doesn't work**

- If the PC is asleep, signed out or unreachable, the command stops after a few seconds. Doma won't start a local build on its own. Wake the PC, check the address and incoming connections, then try again.
- To use ordinary Cargo once, run `DOMA_BUILD_LOCAL=1 cargo build` or `DOMA_BUILD_LOCAL=1 cargo test`. With `tests/queue.sh` or `doma dev`, set the variable on that outer command. To switch back without forgetting the PC, choose a local mode. **Remove** forgets the PC. To stop accepting jobs, clear **Allow other computers to build and run tests here** on the PC.
- If an agent builds locally, check `command -v cargo` in its shell. Doma puts its launcher first in the session and its own `nix develop` shell. Calling another Cargo by absolute path or replacing `PATH` can bypass it. `doma-build-server status` shows the chosen computer.
- Use matching Linux targets. The PC needs a compatible Rust toolchain and the project's native libraries. The laptop needs the libraries the returned program uses. The server rejects `target-cpu=native` in compiler flags because the laptop may lack the PC's instructions.
- Builds that read Git history, ignored files or private dependencies may need local mode. The same goes for tests that need the network or the laptop's devices. See [what the build can reach](SECURITY.md#the-build-server).

On the command line, run `doma-build-server enable --incoming` and `doma-build-server code` on the PC and `doma-build-server connect 100.101.102.103 --code CODE` on the laptop, substituting the address and code. `doma-build-server history` lists jobs as JSON. Use the ID on that computer with `doma-build-server report ID`, `doma-build-server log ID` or `doma-build-server cancel ID`.

### Choosing build tools

On the computer doing the work, the defaults for development builds are LLVM and mold. A project can choose another backend or linker. Linked worktrees share the project settings. Each package can choose its own backend. An override for an external dependency applies to that source and version only.

Open **Build server > Build tools**. Select **All projects** to change the defaults or select a project the server has seen. Explicit choices appear in bold. A file name beside a choice tells you where the project sets it. Select that row to see its key. On the computer with the checkout, you can open the file in Notepad.

To use a different backend for an external dependency, select the project, choose **Add dependency override…** and search for the dependency. Check its version, source and which packages use it. Choose a backend and select **Add**. Under **Dependency overrides** you can change the backend or choose **Remove override** to restore the inherited choice. These settings leave the project's manifest and lockfile untouched.

![Choosing a dependency and a compiler backend in Build tools](images/builds/dependency.png)

In a project, `cargo --doma-tools --json` asks the build computer which tools it has and which choices apply. For help without a connection, use `cargo --doma-help`. One command can override either tool. Put the flags before the Cargo command and after any `+toolchain`.

```sh
cargo --doma-backend=llvm --doma-linker=mold run -p my-app
cargo --doma-backend=cranelift-workspace build
cargo --doma-package-backend=doma-compositor=llvm build -p doma-compositor
cargo --doma-linker=wild test
```

A backend override applies to the whole run, replacing saved exceptions. A package flag is more specific and can be repeated for different packages. Use `--doma-linker=project` for the usual Cargo linker. Each command leaves the saved settings alone. Doma never repeats a command on its own.

Cargo configuration applies to the build, the tests and the documentation tests. For example, `cargo test --config 'env.TZDIR="/usr/share/zoneinfo"'` keeps the selected linker and individual test timings. A linker or linker flag for this target leaves linking to Cargo. A custom runner leaves testing to Cargo. Configuration files must be part of the files sent with the project.

The server reads development preferences from `[workspace.metadata.doma]` in the root `Cargo.toml`. Ordinary stable Cargo ignores them. Doma's own workspace prefers Cranelift with LLVM for `vello_cpu`, `vello_common` and `curve25519-dalek`. Both Vello crates need LLVM because drawing text can run AVX-512 instructions in `vello_common`. On the build computer, install the matching [nightly backend](https://github.com/rust-lang/rustc_codegen_cranelift#usage) with `rustup toolchain install nightly --profile minimal --component rustc-codegen-cranelift-preview --component clippy`. If that optional toolchain is absent, Doma reports the fallback to LLVM. An explicit request for a missing tool fails with instructions. Release builds, other profiles and explicit targets keep the project's usual tools.

The Cargo command for finished programs and **Folder** also selects LLVM for `doma-archives`. Cranelift can replace some AES instructions with traps that stop the program when it tries to use them. Both builds refuse to use the programs if the compiler reports a trap.

## From a failing case to a commit

Run everything after `start` inside the task shell it opens.

```sh
doma dev start explorer-inheritance --case explorer.persistence
doma dev inspect --id explorer.persistence --json
doma dev watch --background
# Edit the persistence logic of Explorer and its regression test in the task worktree.
RUN_ID=$(doma dev check --explain --print-run-id) &&
    doma dev commit --run "$RUN_ID" -m "Show inherited persistence in Explorer"
```

**`start`** opens the task in a [pinned development environment](https://nix.dev/manual/nix/stable/command-ref/new-cli/nix3-develop.html), checks the prerequisites and runs the case once as a baseline. It records the base commit, task scope, diff, known failures and next command, so another agent can pick up where this one stopped.

**`inspect`** goes from a control in the running app to its Rust source, its profile key and the closest case you can run. It can also record what you do on a test screen, with made-up data, as a new regression case. Source locations exist only in development builds.

**`watch`** restores the fixture and reruns the selected case after every edit.

- Colors, fonts and spacing reload directly. Otherwise only the affected Rust programs are rebuilt and restarted.
- Newer edits cancel older work, and late results are thrown away.
- Every frame is matched to the build and the run that asked for it. If compilation fails, the previous frame is marked stale.

**`check`** freezes the selected changes, explains which tests it will run and why, and runs them. [Testing](TESTING.md#what-a-check-runs) describes how it picks the tests. Selected are your edits to files Git already tracks, plus every new file you add with `--include`. `--exclude` leaves an edit out. `check` lists everything it left out. With `--print-run-id`, diagnostics go to stderr and stdout carries only the ID of a passing run.

**`commit`** takes that run ID and commits exactly what passed.

## Commit what was tested

1. `check` builds a [Git tree](https://git-scm.com/docs/git-write-tree) from the task base and the selected changes, using a temporary index.
2. It tests that tree in isolation.
3. `commit` checks that nothing has changed since. If something has, the check runs again.
4. It commits the tree that passed to the task branch, locally.

An earlier result counts only if the tree, base, target, toolchain, locks, features, fixture and test plan are all identical.

The Git work happens outside the sandbox, so an agent never touches Git's own files. Unrelated edits stay as they are, and so does the index of the owner's worktree. In the task's worktree, the index is updated for the committed files only. Without that, Git would show the new commit as a change waiting to be undone. Publishing a branch and activating a build on the host are always separate steps.

## One session per task

Tasks share nothing that one could break for another:

| Each task has its own | So that |
| --- | --- |
| Branch and [Git worktree](https://git-scm.com/docs/git-worktree) | Edits don't mix |
| [Cargo target directory](https://doc.rust-lang.org/cargo/reference/build-cache.html) | Builds don't wait for each other |
| Headless compositor, with its own monitors, scale, rotation and hotplug | Windows and focus stay apart |
| Home folder, browser profile and clipboard | Tests start clean and leave nothing behind |
| Wayland socket, D-Bus session and virtual input | Clicks land in the right place |

The agent and its test processes share one sandbox, with [no way to reach the host's session](SECURITY.md#agents-and-tests). The compositor is the same program that runs on real hardware, or in a window of another desktop.

**Sharing the machine.** One limit covers all compilers, linkers and VMs across every task. Interactive reruns go before background checks. Finished dependencies are shared between trusted tasks, writable caches never are.

**Staying in charge.** You can watch any screen live, pause it or take it over. `doma screen list` names those of a task as `TASK:SCREEN`, for `doma screen watch`, `pause` and `take-over`. Taking over drops the agent's queued input and refuses new input until you hand the screen back. When a task times out, its processes stop and its temporary state is discarded.

## Merging

Two changes can pass on their own and fail together. Before merging, run relevant named non-VM checks on the combined tree against the latest main branch, above all when several agents changed a shared interface.

**Every agent needs the [owner's explicit permission](../AGENTS.md#rules-of-the-owner) to run a full suite or any VM test.** This also applies to scripts and automation. A request to prepare or publish a release grants neither permission.

Releases are checked on a clean Nix build, and on both of the [first computers](DECISIONS.md#the-first-computers) for graphics, sleep, hotplug and the lock screen.

## When nixpkgs moves

After a change of nixpkgs in `flake.lock`, two lists have to follow. One script makes both. It takes about 7 minutes and needs a network, and `nix develop` has its tools:

```sh
tests/queue.sh nix/catalog/update.sh
```

| It writes | What that is |
| --- | --- |
| `nix/catalog/sources.json` | Where the list of all packages for Software comes from |
| `crates/profile/src/needs-system.txt` | The [apps that need a part of the system](ARCHITECTURE.md#apps-that-need-a-part-of-the-system) |

For the second one, it downloads no package. cache.nixos.org has a list of files beside each one, and the script looks for rules for polkit and for services of the system's message bus in there. The cache has no unfree packages, and some apps need settings and not files. So those are in `nix/catalog/needs-system-by-hand.txt`, each with its reason.

**If an app is missing from that list,** it can be installed, and a part of it doesn't work. An app that should ask for permission says that it isn't allowed to, for example. Add its name to the file for those by hand, and run the script again.

## Finished programs

Computers [download Doma's programs](ARCHITECTURE.md#finished-programs) instead of compiling them. The programs go up **before** the commits do. Otherwise computers are offered a version whose programs aren't there yet. For a change confined to Calculator or Mail, see [Patching an app](#patching-an-app). These are the steps for a full set of programs.

```sh
tests/queue.sh nix/programs.sh /tmp/programs                       # 1. Packs them, and writes their hashes into nix/programs.json
tests/commit.sh -m "Name the finished programs" nix/programs.json  # 2. If the file has changed
tests/queue.sh nix/programs.sh --upload /tmp/programs              # 3. Uploads them, and does the check below
git push
```

**Release checks remain required on the exact commit to tag.** Run `tests/queue.sh nix run .#check-release` only with explicit permission for the full suite and VM testing. It runs the non-VM checks, then `vm-boot-menu` and `vm-unlock` one at a time, and `finished-programs` last. The broader command `tests/queue.sh nix run .#check` needs permission for the full suite and all its VM tests.

When the owner asks for a release, [check the permanent copies](#publishing-a-release) before tagging it. Upload a full set only for a new base.

**Before every push of main, run `nix/programs.sh --check`.** It downloads no program. It says whether the last commit names its own programs, whether they are on GitHub, and whether they are the same ones. For app archives it also checks the source history and uses `gh` to check the files in each archive entry on GitHub. Git can do that by itself. Turn it on once in your copy of the repository:

```sh
git config core.hooksPath tests/hooks
```

- **Only the last commit of a push counts,** because Doma Update offers only that one.
- **Only if Doma's programs have changed.** Another sentence in the docs doesn't need an upload. If nothing is new, the script adds nothing.
- **Uploading again is safe.** It adds what is missing, and replaces a file whose upload broke off.
- **A hash in the file stays.** A program that is compiled twice isn't always the same. If yours differs, the script takes the one that is on GitHub. If that one is gone, the script stops, and you decide.
- **The file is no part of the programs.** So the commit with the file has the same programs as the one before it.
- **In the middle of work the file is out of date,** and that is fine. In `nix run .#check`, `finished-programs` comes last and fails until you pack. It only has to pass before a push.
- **A computer can be late by an hour.** Nix remembers for that long that a program wasn't there.
- **A fork** changes the address in `nix/repository.nix` and packs its own programs. If it offers none, it deletes `nix/programs.json`. The archive pilot uses only the official repository.

### Patching an app

**0.2.7 needs a new base.** It changes services as well as apps. Build and check its own full set of programs by the usual route above. A trial with Calculator over 0.2.6 tests the mechanism only. It can't supply the programs of 0.2.7.

For a later patch, start with a checked base commit that has `nix/programs.json` and no `nix/archives.json`. Its programs must already be in `programs-releases`. Keep that base until something outside the supported apps changes. For a new base, leave out the archive list and pack the full source, including all app changes so far.

| Change since the base | What to prepare |
| --- | --- |
| `apps/calculator/src/` | `doma-calculator` |
| `apps/mail/src/` or `crates/mail/src/` | `doma-mail`, which also runs the message renderer. The picture reader must still fit |
| A separate helper, shared crate, dependency, service, system file or library change | A new checked base. Never put a privileged program in an app archive |

Keep one clean Git worktree at the same path and use the same [Build server](#building-rust-on-another-computer) across patches. This keeps the compiled dependencies warm. Commit the edits there first. Leave the previous `nix/archives.json` in place if there is one. Don't edit the worktree while a build waits or runs.

**Build the tools.** Run these Bash examples from the worktree root. Check the selected server before continuing and check the successful job in its history. The tools have their own Cargo workspace and lock file, so changing them leaves the apps' dependencies alone. Packing needs `readelf` and `strip`.

```sh
set -euo pipefail
command -v cargo
doma-build-server status
export CARGO_TARGET_DIR="$PWD/target/program-tools"
tests/queue.sh cargo build --locked --manifest-path tools/programs/Cargo.toml --bins
doma-build-server history
tools="$CARGO_TARGET_DIR/debug"
```

**Prepare locally.** Set `version` to the patch number without `v`, `base` to the full commit ID of the checked base and `previous_sha` to the full commit ID of the last published patch on that base. Use `-` for `previous_sha` on its first patch. Both commits must be in this checkout's history. Have the base programs in the Nix store. The source hash below covers the base tree, a different hash from any of its programs.

```sh
work=$(mktemp -d)
out="$work/upload"
source_sha=$(git rev-parse HEAD)
base_hash=$(nix flake prefetch --offline --json "git+file://$PWD?rev=$base" | jq -er .hash)
previous=-
if [[ $previous_sha != - ]]; then
  previous="$work/previous.json"
  git show "$previous_sha:nix/archives.json" > "$previous"
fi
"$tools/prepare-programs" "$version" "$base" "$base_hash" programs - "$previous_sha" "$out"
```

The first dash selects the base's own `bin` directory from `nix/programs.json`. Use a new output directory outside the checkout. The driver compares the source with both commits. It queues one locked development build for the changed apps and checks the executables against Cargo's report and the Build server job. A revert to the base drops the entry. A patch that only carries earlier entries forward or removes them needs no Cargo job.

`$out/programs.json` lists **all** replacements from the base. The driver strips each executable and writes a `.tar.zst` file only for new bytes. Keep this directory unchanged. Earlier archives belong in a separate [offline test](TESTING.md#testing-an-app-archive) directory.

**Two commits matter.** `base` is the checked set of programs. `source` is the full Git ID of the clean checkout just used for the patch. The driver records it before you commit the list, so the list never has to name its own commit. Keep that history available to `deliver` and `nix/programs.sh --check`. They check that the commit to publish descends from `source` and still has the same build inputs. `deliver` also checks the previous list against the one at `source`.

For a packer test, the lower-level command is `doma-programs pack VERSION BASE_SHA BASE_NAR_HASH SOURCE_SHA BUCKET BASE_BIN PREVIOUS OUT [BINARY ...]`. Supply the real base bin directory and a previous list **file** or `-`. This command alone doesn't select or build the apps.

**Pin the candidate.** After reviewing the result, copy the list byte for byte and commit it locally. Keep the base's `nix/programs.json`. Here and in `deliver`, `previous` names the saved **file**, or `-` on the first patch.

```sh
[[ $(git rev-parse HEAD) == "$source_sha" && -z $(git status --porcelain) ]]
jq -e --arg s "$source_sha" '.source == $s' "$out/programs.json"
cp "$out/programs.json" nix/archives.json
tests/commit.sh -m "Pin the app archives for $version" nix/archives.json
"$tools/doma-programs" verify nix/archives.json "$previous" "$out"
candidate=$(git rev-parse HEAD)
```

Run the [offline test](TESTING.md#testing-an-app-archive) on this commit, then continue with step 3 of [Preparing a release locally](#preparing-a-release-locally). Local preparation ends before any upload, tag or draft.

## The list of printers

`crates/printing/data/models.tsv` says which printer needs which driver. It has only names of printers and files, from the drivers themselves and from the free lists of OpenPrinting and HP, and its first lines name them with their licenses. When `flake.lock` moves and `nix build .#checks.x86_64-linux.printer-models` says that a file is gone, or when a driver is added, make it again:

```sh
packages=$(nix build --no-link --print-out-paths --inputs-from . nixpkgs#brlaser nixpkgs#splix nixpkgs#epson-escpr nixpkgs#epson-escpr2 nixpkgs#foomatic-db nixpkgs#hplip)
cargo run -p doma-printing --example models -- $packages > models.tsv && mv models.tsv crates/printing/data/
```

HP's package is only needed for one file in it, and no computer with Doma gets it.

## Release pages

**Every release goes to Doma Update.** It follows the version tags in Git and uses the [finished programs](#finished-programs). It doesn't need an ISO. From 0.2.7 on, the last number decides what else to prepare and publish.

| Version | What goes on the GitHub release |
| --- | --- |
| Patch, such as 0.2.7 | The page with its pictures. If the tag has `nix/archives.json`, attach that file as `programs.json` alongside GitHub's source downloads. Skip building, packing and uploading all five installer files, even during local preparation |
| `x.y.0`, such as 0.3.0 | The page and five matching files. Include `doma.iso`, `doma.iso.sha256`, `try-doma.sh`, the Try Doma `.deb` and the AppImage |

Write the page for somebody who wants to see what is new. Its text goes in `docs/releases/vVERSION.md` and its pictures in `docs/images/releases/vVERSION/`. Keep this order.

1. **One large picture of the desktop,** and two or three sentences: what this version is, and why somebody would want it.
2. **In short:** three to five lines, which [a program reads, too](#in-short).
3. **What's new:** a table with two columns. It has only the biggest changes, 8 to 10 of them, and the most visible ones first. Each is a picture, a bold name, and one or two short sentences about what you can do now, not about how it is made. Below the table stands *...and many more!* A folded list of small things can follow, with at most ten lines.
4. **Update** says how to install the update in Doma Update. **Try it** warns about losing files. For `x.y.0`, link all five downloads under that tag. For a patch, link to **Try it** on the installer page for that series, [0.2.6](https://github.com/darkcodi/doma-os/releases/tag/v0.2.6#try-it) until 0.3.0, then `x.y.0`. Never point a download at the patch tag or `latest`. Say which version starts, how to update after signing in and [when a restore can fail](INSTALLER.md#getting-everything-back).
5. **Good to know:** what doesn't work yet and what nobody has tried, from [Status](STATUS.md).
6. Fold **licenses and source code** away in `<details>`. Include the files and checksum when there is a new installer. Keep the [sources of the other programs](INSTALLER.md#making-an-image) with the version that ships them.

**Pictures** are real ones of that version, from a [virtual screen](TESTING.md#virtual-screens) of 1920 × 1080 at 150%, with made-up people. System Properties and the free space in Explorer show the computer that the screen runs on, so look at them twice. In the table, a picture is only about 400 pixels wide. So cut out the window or the menu that it is about, three units wide and two high. They are saved as WebP without loss, or as PNG, below 300 KB each.

### Preparing a release locally

Keep the candidate on this PC until the owner asks for the release. No GitHub draft, tag or release upload. Ordinary work on `main` and its program cache continues.

1. **For a full set of programs**, set the version in `Cargo.toml` and [`nix/starter/doma.toml`](INSTALLER.md#making-an-image). Update `Cargo.lock`, `crates/profile/tests/data/schema.json` and `nix/starter/setup.json` too. **For an app archive**, the Doma version comes from `version` in `nix/archives.json`. Leave the Cargo versions, lock file, schema and both starter files at the base's values. Change the release link in the candidate README. Change its installer link and the links in [Installer](INSTALLER.md) only for a new installer.
2. Take the pictures, write the page and check it. The `release_pages` test in `doma-fakes` checks the pictures, **In short** and the download links. Commit the changes locally. [Pack the finished programs](#finished-programs) and commit `nix/programs.json` if it changed, or [prepare and test the app archives](#patching-an-app) on this source.
3. Record the version and the exact commit. Only with explicit permission for the full suite and VM testing, run `tests/queue.sh nix run .#check-release` on that clean commit. Otherwise report the release checks as pending. Patches keep **every** check, including `try-doma` with a dummy file, both VM tests and `finished-programs`.
4. **Only for `x.y.0`**, run `tests/queue.sh nix build --out-link result-image .#image` and `tests/queue.sh nix build --out-link result-try .#try-doma` on that same commit. Put the ISO and its checksum from `result-image/`, both packages from `result-try/` and `nix/iso/try-doma.sh` together. Run `sha256sum --check doma.iso.sha256` in that folder. Read `image.toml` with `dpkg-deb --fsys-tarfile FILE.deb | tar -xO ./usr/lib/doma-try/image.toml`. The two packages share this file. Check the size and SHA-256 of the ISO and its address ending in `releases/download/vVERSION/doma.iso`.

If the version or commit changes, prepare and check the new one. The aim is to publish within five minutes once that exact commit is ready. Never leave out a check to make the time.

### Publishing a release

**Only when the owner asks**, put the prepared commit on `main`. Check that the version and commit still match. Run `tests/queue.sh nix run .#check-release` on the clean commit to tag only with explicit permission for the full suite and VM testing. If permission is missing, report the checks as pending. Do not publish until all required checks pass.

**For an app-only patch**, reuse the checked base already in `programs-releases`. Never repack it or run either upload mode of `nix/programs.sh` for this patch. Use the recorded commit, tools and files from [Patching an app](#patching-an-app). The first command with `deliver` lists the missing files on GitHub. The next adds only missing files and checks again. The last checks all referenced archives, including earlier ones. Stop if anything is still missing or differs in size or SHA-256. No mode creates a release, replaces a file or uploads the list.

```sh
set -euo pipefail
[[ $(git rev-parse HEAD) == "$candidate" && -z $(git status --porcelain) ]]
jq -e --arg v "$version" '.version == $v' nix/archives.json
"$tools/deliver" "$previous" "$out"
"$tools/deliver" --upload "$previous" "$out"
"$tools/deliver" --check "$previous" "$out"
```

The archive entries on GitHub must already exist and be published. Start with `programs`. When the next files would exceed 1,000 assets, use `programs-2`, then `programs-3`, and so on. Choose the new entry when preparing the patch and check the resulting commit again. Leave earlier archives where they are.

**For a new base**, follow [Finished programs](#finished-programs) for the usual upload to `programs-main`. Before creating the tag, run `tests/queue.sh nix/programs.sh --upload --release /tmp/programs` to put the new base in `programs-releases`.

**For both routes**, run `nix/programs.sh --check` before pushing `main`. Verify the permanent copies separately before tagging. For each path in `nix/programs.json`, compare its `narHash` with `NarHash` in the corresponding `.narinfo` in `programs-releases`. Check that the file named by its `URL` is there too. The usual `--check` can also find copies in `programs-main`, which expire. Stop if the permanent copies are missing or the commit needs a change. Push the text and pictures before publishing the page, which reads them from `https://raw.githubusercontent.com/darkcodi/doma-os/main/docs/images/releases/…`.

Tag the checked commit and push that tag. Set `version` to the release number without the `v`. For an installer, set `installer` to the folder prepared above. In Bash, compare the attachment with the tagged file before sending it.

```sh
set -euo pipefail
files=()
if [[ $version == *.0 ]]; then
  files=("$installer"/{doma.iso,doma.iso.sha256,try-doma.sh}
         "$installer/try-doma_${version}_amd64.deb" "$installer/Try-Doma-$version-x86_64.AppImage")
elif git cat-file -e "v$version:nix/archives.json" 2>/dev/null; then
  git show "v$version:nix/archives.json" | cmp - "$out/programs.json"
  files=("$out/programs.json")
fi
gh release create "v$version" --verify-tag --title "Doma OS $version" \
  --notes-file "docs/releases/v$version.md" "${files[@]}"
```

Check the published tag, page, pictures and links. Compare any attached `programs.json` with the tagged `nix/archives.json` byte for byte. There should be five installer files on `x.y.0` and none on a patch. Leave earlier release pages, pictures and downloads untouched.

### After a release

**After every release, including a patch,** update the line in `nix/released.nix` and commit it on `main`. The test of a [real update](TESTING.md#acceptance-tests) starts with the newest release, even when the installer is older. Once the tag and permanent programs are on GitHub, this prints the line.

```sh
tests/nix.sh flake prefetch --json "github:darkcodi/doma-os/v$version" |
  jq --raw-output '"\"github:darkcodi/doma-os/\(.locked.rev)?narHash=\(.hash | @uri)\""'
```

### In short

Doma Update shows these lines beside a new version. So they always look the same, right below the first paragraph:

```markdown
## In short

- Doma has its own Terminal and Calculator now.
- Firefox looks like the rest of Doma, also in a private window.
- Choose an older version of your desktop when the computer starts.
```

- **The heading** is `## In short`, with an empty line above and below.
- **Three to five lines** follow, and each begins with `- `. The first empty line ends the list.
- **Each line is one sentence** of at most 80 characters, with a full stop. It has no links, no bold words and nothing else but words.

## Keeping the code testable

Profile logic, apps and system adapters live in [separate crates](ARCHITECTURE.md#where-the-code-goes). Folder inheritance, for example, is tested in the profile crate without a compositor. Explorer is then tested for the interaction itself.

`AGENTS.md`, at the root of the repository, maps each component to its commands and tests.

## Measuring the loop

Three edits stand for everyday work: a color, the logic of Explorer, and the shared profile schema. Each is measured with one agent and with two.

- **Measure** the median and 95th percentile of the time from saving a file to the first correct frame, to the first failure and to a verified commit.
- **Separate** time spent queueing, [compiling and linking](https://doc.rust-lang.org/cargo/reference/timings.html), starting up and testing.
- **Report** cold and warm results apart, with retries and cache hits.
- **Fix** the largest measured delay first.
