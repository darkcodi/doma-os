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
| `doma keys` | Says how [Doma Keys](DOMA_KEYS.md) is, starts commands with values from there, and moves tokens in and out | [Doma Keys](DOMA_KEYS.md#in-a-terminal) |
| `doma keys lying` | Says which keys lie around in your files, without the keys themselves. With `--now` it looks through all files first | [Security](SECURITY.md#keys-that-lie-around) |
| `doma holes` | Says which packages in your projects are on the public list of known holes | [Security](SECURITY.md#known-holes-in-packages) |
| `doma hit` | Says whether a bad package was ever on this computer | [Security](SECURITY.md#was-i-hit) |
| `doma look` | Says what a project starts by itself, and allows or blocks it if you type that | [Security](SECURITY.md#projects-of-somebody-else) |
| `doma test` | Boots a profile and a Doma build together and runs a case | [Testing](TESTING.md#boot-the-exact-change) |
| `doma screen` | Opens a virtual screen, reads it and acts on it | [Testing](TESTING.md#virtual-screens) |
| `doma replay` | Runs a recorded failure again | [Testing](TESTING.md#when-a-test-fails) |
| `doma-build-server` | Connects two Doma computers and shows the results of Rust builds and tests | [Building Rust on another computer](#building-rust-on-another-computer) |

## Building Rust on another computer

**On one computer**, open **Control Panel > System and maintenance > Build server**. Choose **Set up…**, then **Local build server** and **Finish**. This gives Cargo commands from your terminal, editor or coding agent the same queue, cache and Build Monitor reports as remote jobs. It opens no network port. **Turn off** goes back to ordinary Cargo.

**With Doma on two computers**, keep the files on the laptop and compile on the PC. This works for Doma itself and for other Rust projects.

1. On the PC set up the local build server as above and turn on **Allow other computers to build and run tests here**. The first start can take a while, because Doma downloads the compiler, libraries and tools, about 1 GB. It compiles none of them. Build server shows how much has arrived, and until it is ready, Cargo goes on as before. Stay signed in on the PC.
2. For [Tailscale](DESIGN.md#tailscale), sign in to the same account on both computers. On the PC turn on **Let the other devices connect to this computer**. Find the PC's Tailscale IP address.
3. On the PC choose **Get a code**. On the laptop open **Build server** and choose **Set up…**, **Remote build server** and **Next**. Enter the PC's Tailscale address and the **One-time code**, then choose **Finish**. Nothing starts on the laptop, and it downloads no compiler.

![The page for a remote build server in Set Up Build Server, with a Tailscale address in the IP address field](images/builds/address.png)

On a network without Tailscale, let the laptop reach TCP port 42173 on the PC. Use the PC's local IP address and the code. On every network the code works once, for ten minutes. [What each computer can see](SECURITY.md#the-build-server).

**What shows depends on the choice.** The local build server has **Builds from other computers** and the tabs **Build tools**, **Limits** and **Permissions**. With a remote one, that computer uses its own. An older version of Doma could allow builds from other computers with every choice. If that is still on, it shows until you turn it off. **Turn off** and a change to a remote server end builds from other computers, and Doma says so first.

**Try it.** In a Rust project on the laptop, run `cargo build`. Open [Build Monitor](DESIGN.md#build-monitor) on either computer and select the run. Change one source file and build again. Look under **Transfers** to see what the PC already had.

**To work from a local checkout**, open [Doma Update](DESIGN.md#doma-update), choose [**Folder**](INSTALLER.md#where-doma-comes-from) and browse to it. Choose **Check now**, review the changes and choose **Use this source**. When the build finishes, choose **Activate**.

**For later edits in that folder**, choose **Check now** and then **Install**. Tracked edits and deletions count, even before a commit. With a local or paired build server selected, **Install from a folder** appears in Build Monitor when the computer needs programs. A second edit can reuse the server's work. Doma uses lighter optimization for its own programs on this route, so they may run slower.

Use a [computer you trust](SECURITY.md#the-build-server) with the same processor architecture and compatible Doma packaging. The installed server checks the workspace manifests, dependency locks and toolchain. A new dependency or changed recipe can require updating the server first. If the server is unavailable, unpaired or incompatible, fix the problem and retry the update. Doma won't switch to compiling on the laptop by itself. A new Folder build needs a selected local or paired server. With the server off or set to normal, Doma can reuse the installed programs for unchanged source. It starts no build by itself.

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

- If the build server on this computer doesn't start, Build server says why and has **Try again**. Its settings and your profile are as they were. **Stop** there ends a download or a start that takes too long. In a terminal, `doma-build-server enable` waits until the server is ready, and Ctrl+C does the same as **Stop**. The messages of the download are in `journalctl --user -u doma-build-tools.service`.
- If the PC is asleep, signed out or unreachable, the command stops after a few seconds. Doma won't start a local build on its own. Wake the PC, check the address and incoming connections, then try again.
- To use ordinary Cargo once, run `DOMA_BUILD_LOCAL=1 cargo build` or `DOMA_BUILD_LOCAL=1 cargo test`. With `tests/queue.sh` or `doma dev`, set the variable on that outer command. To switch back without forgetting the PC, choose **Turn off**, or **Change…** and the local build server. The way back needs no new code. `doma-build-server disconnect` forgets the PC. To stop accepting jobs, clear **Allow other computers to build and run tests here** on the PC.
- If an agent builds locally, check `command -v cargo` in its shell. Doma puts its launcher first in the session and its own `nix develop` shell. Calling another Cargo by absolute path or replacing `PATH` can bypass it. `doma-build-server status` shows the chosen computer.
- In an [app that runs in a room](APP_ISOLATION.md), Cargo uses the same build server, if the app may start `cargo`. If a package is missing there, build the project once in Terminal. [Why](SECURITY.md#the-build-server). `cargo fmt`, `cargo metadata` and others that don't build need rustup in a room.
- Use matching Linux targets. The PC needs a compatible Rust toolchain and the project's native libraries. The laptop needs the libraries the returned program uses. The server rejects `target-cpu=native` in compiler flags because the laptop may lack the PC's instructions.
- Builds that read Git history, ignored files or private dependencies may need local mode. The same goes for tests that need the network or the laptop's devices. See [what the build can reach](SECURITY.md#the-build-server).

On the command line, run `doma-build-server enable --incoming` and `doma-build-server code` on the PC and `doma-build-server connect 100.101.102.103 --code CODE` on the laptop, substituting the address and code. `doma-build-server history` lists jobs as JSON. Use the ID on that computer with `doma-build-server report ID`, `doma-build-server log ID` or `doma-build-server cancel ID`.

### Choosing build tools

On the computer doing the work, the defaults for development builds are LLVM and mold. A project can choose another backend or linker. Each package can choose its own backend. An override for an external dependency applies to that source and version only.

With the local build server, open **Build server > Build tools**. Select **All projects** to change the defaults or select a project the server has seen. Explicit choices appear in bold. A file name beside a choice tells you where the project sets it. Select that row to see its key. On the computer with the checkout, you can open the file in Notepad.

**A project has one row,** named after its repository, and a choice there counts for all of its worktrees, clones and copies on that computer. A copy without the address of the repository belongs to it if they share at least three workspace packages by name, and those are three quarters of the larger one. If that fits two repositories, it keeps a row of its own. So does a copy with choices of its own, until you set them back to the default. What another computer builds here has a row of its own. When the folder of a project is gone, its row goes, and your choices stay in the profile. **Permissions never follow that:** each repository with its worktrees, each clone and each copy has its own.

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

The server reads development preferences from `[workspace.metadata.doma]` in the root `Cargo.toml`. Ordinary stable Cargo ignores them. Doma's own workspace prefers Cranelift with LLVM for `vello_cpu`, `vello_common` and what encrypts, such as `age` and `curve25519-dalek`. They use instructions of the processor that Cranelift doesn't have, and a program ends when it comes to one. On the build computer, install the matching [nightly backend](https://github.com/rust-lang/rustc_codegen_cranelift#usage) with `rustup toolchain install nightly --profile minimal --component rustc-codegen-cranelift-preview --component clippy`. If that optional toolchain is absent, Doma reports the fallback to LLVM. An explicit request for a missing tool fails with instructions. Release builds, other profiles and explicit targets keep the project's usual tools.

The [shared Cargo command](../services/build-server/src/folder/recipe.rs) for finished programs, app patches and **Folder** selects LLVM for the packages where Cranelift can replace an instruction with a trap. This includes code for drawing, images, archives and encryption. A build can succeed and still abort on the first request to the profile service. When a dependency changes, check the programs and the compiled libraries for unsupported instructions. An inlined function can put the trap in the package that calls it. These exceptions apply only to that command and leave the saved choices alone.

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

**A full suite needs the [owner's explicit permission](../AGENTS.md#rules-of-the-owner), and VM tests run only for an `x.y.0` release.** So a merge starts neither, also not through a script or automation.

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

## When Rust moves

A new Rust needs three lines: the version in `rust-toolchain.toml`, and in `nix/build-tools.nix` a commit of nixos-unstable with its checksum. The nixpkgs in `flake.lock` has to know that version, too.

**Why there is a second nixpkgs.** cache.nixos.org has Clippy and rustfmt only for the one Rust that a nixpkgs uses for its own packages. The stable nixpkgs in `flake.lock` stays at an older Rust, so whoever took the two from there would compile them, which takes a slow computer very long. The commit in `nix/build-tools.nix` is one in which the new Rust is that one. A build server gets `rustc`, Cargo, Clippy and rustfmt from it, and everything else from `flake.lock`. All four come together, because Clippy works only with the compiler it was built with.

```sh
rev=$(curl --fail --silent --show-error --location https://channels.nixos.org/nixos-unstable/git-revision)
echo "$rev"
nix store prefetch-file --unpack --name source "https://github.com/NixOS/nixpkgs/archive/$rev.tar.gz"   # Prints the checksum
```

Commit both, and ask the cache:

```sh
nix/build-tools.sh --check
```

- **It names what every build server would compile.** It takes a few seconds, and it downloads and builds none of the tools. `nix/programs.sh --check` runs it before a push of `main`.
- **If nixos-unstable has another Rust than you want,** Nix says so. For an older one, take an earlier commit of that channel. For a newer one, wait: nixos-unstable usually follows some weeks after a new Rust.
- **After a change of nixpkgs in `flake.lock`,** nothing has to follow here. Only a newer glibc there needs a newer commit, and Nix says that, too.
- **On a computer with enough power,** `tests/queue.sh nix build --no-link .#checks.x86_64-linux.build-server` downloads the tools and tries them: a small program with a macro, Clippy and rustfmt.
- **With another build of the compiler,** each build server compiles its projects once more, and some of the finished programs can change.

## Finished programs

Use the same [Build server](#building-rust-on-another-computer) and the same clean, persistent Git checkout for `main`, system releases and app patches. Commit the source first. Leave the previous `nix/archives.json` in place and keep the full Git history. Avoid editing the checkout while a job waits or runs.

The server runs one locked Cargo build of the Linux programs, including helpers and generators. The development profile keeps the LLVM and Cranelift choices for each package, the selected linker (including mold) and optimized dependencies. The build disables LTO and debug assertions and strips symbols on the server. It leaves out the packages that only tests need, because Cargo gives each program the features that all packages of a build want together. They are in `LEFT_OUT` in the [recipe](../services/build-server/src/folder/recipe.rs), and `a_finished_program_has_nothing_that_is_only_for_tests` says when one is missing there. Keep the checkout, its `target/fast` directory and the server's Cargo cache warm. The aim is five minutes with warm dependencies. The first build, changes to shared code and uploads can take longer.

### Patching an app

An edit to Calculator, Mail or another app follows the same steps as a change to a service. Cargo decides what needs to compile. The packer compares each executable with the previous pin. Identical bytes keep the entire previous entry, including its GitHub location. The first complete list needs every program. Later lists include every program too, so computers can skip versions, but only changed archives go into the upload directory.

For a change only to documentation or other [metadata](../tools/programs/metadata.txt), keep the current version and list. Skip preparation and upload when `nix/programs.sh --check` passes. A new release number still needs a new list. Never rebuild or upload a Nix package cache for a new version. To check the permanent copies of a release from 0.3.0 on, use `nix/programs.sh --check --commit v0.3.0`. Older ones [have none](ARCHITECTURE.md#older-sources).

### Preparing the programs

Run these commands in Bash at the root of the checkout. Use the Doma Cargo launcher and the owner's selected local or paired server. Stop if the launcher, destination or job in the history is wrong. Keep the tools separate from the outputs to install.

```sh
set -euo pipefail
command -v cargo
doma-build-server status
export CARGO_TARGET_DIR="$PWD/target/program-tools"
tests/queue.sh cargo build --locked --manifest-path tools/programs/Cargo.toml --bins
doma-build-server history
tools="$CARGO_TARGET_DIR/debug"
```

For a release, set `version` to the intended number without `v`. On `main`, keep the version in the current list, or use the workspace version for the first list. `bucket` is always [`programs`](#uploading-the-programs). Save the previous list outside the checkout. Keep the directory and variable values with the candidate until publication.

```sh
source_sha=$(git rev-parse HEAD)
[[ -z $(git status --porcelain) ]]
work=$(mktemp -d)
out="$work/upload"
previous=-
bucket=programs
efi=-
if [[ -f nix/archives.json ]]; then
  previous="$work/previous.json"
  git show "$source_sha:nix/archives.json" > "$previous"
fi
```

**Choose the boot menu before building.** Leave `efi=-` to carry over the last complete pin if the firmware inputs still match. These are the source of `crates/boot-menu` and `crates/splash`, their dependencies, the Rust version and the four files in `crates/look/assets` that the menu is drawn from. Any other icon keeps the boot menu. For the first complete list, set `efi="$work/firmware"` and run `"$tools/prepare-firmware" "$efi"` to reuse the installed 0.2.6 boot menu, or `"$tools/prepare-firmware" --from "$file" "$efi"` with a saved copy. Both check the original SHA-256 and firmware inputs against this commit. Keep the source history available for these checks.

With different inputs or no matching copy, set `efi="$work/firmware"` and run `"$tools/prepare-firmware" --build "$efi"` instead. The compiler of a build server has no library for `x86_64-unknown-uefi`, so Nix gets that and the linker first, from `boot-menu-tools` in this checkout. Compiling the library takes less than a minute, and later builds find it in the store.

**With a paired server,** `--build "$efi"` stops and says what to do, because the other computer has a Nix store of its own. In a checkout of the same commit on that computer, run `nix build --out-link ~/boot-menu-tools .#boot-menu-tools` and keep the link until the end. Then use `"$tools/prepare-firmware" --build "$sysroot" "$linker" "$efi"` here. `sysroot` is where `~/boot-menu-tools/sysroot` leads, and `linker` is `bin/lld-link` in the folder that `~/boot-menu-tools/linker` leads to.

All of these commands write the checked boot menu and `firmware.json` into a **new** directory. A mismatch stops preparation. The linker writes the time into the boot menu, so each new build has another SHA-256, also from the same source.

**Prepare and pin the files.** The driver queues Cargo itself and checks its job and outputs. Choose a new `out` directory outside the checkout. The driver creates it. Review the results before committing the list. The first complete pin also removes the old Nix cache list. Earlier tags keep their own copies.

```sh
"$tools/prepare-programs" --all "$version" "$bucket" "$efi" "$out"
doma-build-server history
[[ $(git rev-parse HEAD) == "$source_sha" && -z $(git status --porcelain) ]]
jq -e --arg s "$source_sha" --arg v "$version" \
  '.format == 2 and .source == $s and .version == $v' "$out/programs.json"
cp "$out/programs.json" nix/archives.json
pin_files=(nix/archives.json)
if [[ -f nix/programs.json ]]; then
  rm nix/programs.json
  pin_files+=(nix/programs.json)
fi
tests/commit.sh -m "Pin the finished programs for $version" "${pin_files[@]}"
"$tools/doma-programs" verify nix/archives.json "$previous" "$out"
candidate=$(git rev-parse HEAD)
```

Run the [offline assembly check](TESTING.md#testing-an-app-archive) with all referenced files in a separate directory. Keep the upload directory unchanged. Leave the resulting `$work/checked` link in place for subsequent checks and installer assembly. **When preparing a release locally, stop before any upload.** Continue with [the release checks](#preparing-a-release-locally).

### Uploading the programs

Publish the programs before pushing a changed `main`. For a release candidate, wait for [the owner's request and the required checks](#publishing-a-release). Use `gh` authenticated to the official repository. The commands below are for the recorded commit and files. `programs` is the only entry of this kind on the releases page. The two package caches from before, `programs-releases` and `programs-main`, go once 0.3.0 is out.

**All archives go into `programs`, and there is never a second entry.** The [owner decided that](DECISIONS.md#the-product). GitHub allows 1,000 files in it, and `deliver` stops before that. Then files of older versions go:

- **These stay:** every archive in the list of the latest release, in that of `main` on GitHub, in the new list, and in the current list of each branch and worktree, because another agent may be about to push. Lists of `main` that a newer one has replaced don't count, also those since the latest release.
- **The others go** with `gh api -X DELETE repos/darkcodi/doma-os/releases/assets/ID`, one after the other. Save their names first. Afterwards, check that none is missing for the lists that stay, also with `nix/programs.sh --check --commit` and the tag of the latest release.

A computer keeps the older versions that it has. It can't get others any more.

**For every upload**, first list the missing files. After checking that plan, add only missing files and verify every referenced archive again. The tools check the exact source, previous pin and staged files. A missing retained file, an incomplete upload, a duplicate name or a different size or SHA-256 stops publication. Repeating a successful upload adds nothing. Never replace a file, and delete only as described above.

```sh
set -euo pipefail
[[ $(git rev-parse HEAD) == "$candidate" && -z $(git status --porcelain) ]]
jq -e --arg v "$version" '.format == 2 and .version == $v' nix/archives.json
"$tools/deliver" "$previous" "$out"
"$tools/deliver" --upload "$previous" "$out"
"$tools/deliver" --check "$previous" "$out"
nix/programs.sh --check
```

**When several local pins are waiting for one push**, fetch `origin/main` and use `"$tools/deliver" --chain "$base" "$out1" "$out2"` with `base=$(git rev-parse origin/main)`. Give it one original upload directory for every change to `nix/archives.json` since that commit, oldest first. It checks every stage against its source and previous pin, checks the published files and lists only missing archives needed by `HEAD`. Review the plan, then repeat with `--upload` and finally `--check` before `--chain`. Keep the checkout clean and the same base throughout.

**Before every push of main, run `nix/programs.sh --check`.** It checks the complete list, the source commit and GitHub's inventories, including retained files, without downloading programs. It also asks whether cache.nixos.org has [every tool of the build server](#when-rust-moves), and needs Nix for that. To have Git check the exact commit that will become `main`, set `git config core.hooksPath tests/hooks` once. The script only checks. It has no build or upload mode.

## The list of printers

`crates/printing/data/models.tsv` says which printer needs which driver. It has only names of printers and files, from the drivers themselves and from the free lists of OpenPrinting and HP, and its first lines name them with their licenses. When `flake.lock` moves and `nix build .#checks.x86_64-linux.printer-models` says that a file is gone, or when a driver is added, make it again:

```sh
packages=$(nix build --no-link --print-out-paths --inputs-from . nixpkgs#brlaser nixpkgs#splix nixpkgs#epson-escpr nixpkgs#epson-escpr2 nixpkgs#foomatic-db nixpkgs#hplip)
cargo run -p doma-printing --example models -- $packages > models.tsv && mv models.tsv crates/printing/data/
```

HP's package is only needed for one file in it, and no computer with Doma gets it.

## The add-on of Doma Keys

Firefox loads `services/keys-firefox/addon` at each start, [without a signature](DOMA_KEYS.md#without-a-signature). So a change in it is in Firefox after an update of Doma and the next start of Firefox.

**After a change of the add-on or of the loader, and whenever `flake.lock` brings a new Firefox,** try it on a virtual screen. The head of the script says what to build before. No check does this by itself.

```sh
services/keys-firefox/examples/try.sh TARGET STAGE              # The whole way from a click in a page to Doma Keys and back
ONLY=starts services/keys-firefox/examples/try.sh TARGET STAGE  # Restarts, a crash, a newer add-on, a broken loader
services/keys-firefox/examples/room/room.sh TARGET STAGE         # The first one in a room
```

If a new Firefox doesn't load it any more, the journal has a line with *Doma Keys isn't in this Firefox* and the reason. Repair `services/keys-firefox/loader/loader.js`. Until then, Firefox saves passwords itself.

### With a signature of Mozilla

Nobody needs this today, and the owner doesn't want to give the add-on away. It would be of use if Firefox didn't let Doma load an add-on any more, or for a Firefox that isn't from nixpkgs. **Only the owner can start it,** because it takes an account at Mozilla.

**Once:**

1. Make an account at [addons.mozilla.org](https://addons.mozilla.org), turn on two-factor authentication, and accept the agreement.
2. Make an API key there, under **Tools › Manage API Keys**, and put its two values into Doma Keys as a project in the folder of this repository: `WEB_EXT_API_KEY` (the issuer) and `WEB_EXT_API_SECRET`.

**For each version:**

1. Give it a higher `version` in `manifest.json`, and try it as above.
2. `doma keys run -- cargo run -p doma-addon-signing -- sign`. It uploads the add-on, waits, compares what comes back with what it has sent, and puts `keys.xpi` and `signed.json` into `services/keys-firefox/signed`. Mozilla can take a day. Start it again then, and it goes on with the same upload, also on another computer.
3. Commit both files. Nix compares the checksum. From then on, a policy installs that file, and Firefox no longer loads the folder.

It goes into Mozilla's channel for add-ons that a policy installs (`enterprise`). If Mozilla says no to that, `--channel unlisted` takes the other one, for add-ons that aren't listed anywhere. The name of the add-on, `keys@doma.os`, stays forever: Firefox takes one with another name for another add-on. Firefox never goes back to an older one. So a new add-on has to work with older versions of Doma, too: only add fields to its messages.

**Nobody has tried this with the real Mozilla.** The test has a made-up one.

## Release pages

**Every release goes to Doma Update.** It follows the version tags in Git and uses the [finished programs](#finished-programs). It doesn't need an ISO. From 0.2.7 on, the last number decides what else to prepare and publish.

| Version | What goes on the GitHub release |
| --- | --- |
| Patch, such as 0.3.1 | The page with its pictures. Skip building the image, even during local preparation |
| `x.y.0`, such as 0.4.0 | The page with its pictures, and `doma.iso` |

GitHub adds the source code to both. **Nothing else goes there:** no file with a checksum, no script, no app and no list of programs. The [owner decided that](DECISIONS.md#the-product) on 31 December 2026, for the older releases, too. The page has the SHA-256 of the image. It is in the source that the image is made from, so it can't know that number yet, and has the word `SHA256-OF-DOMA-ISO` there until [the image is out](#after-a-release). Doma reads the list of [finished programs](#finished-programs) in the source, as `nix/archives.json` at the tag. The programs themselves have [entries of their own](#uploading-the-programs) on GitHub, which are no releases of Doma.

Write the page for somebody who wants to see what is new, in simple words. Its text goes in `docs/releases/vVERSION.md` and its pictures in `docs/images/releases/vVERSION/`. **It has only what is new.** How to update, what doesn't work yet and what nobody has tried belong into the docs, such as [Before you update](INSTALLER.md#before-you-update-to-030) and [Status](STATUS.md). The [owner decided that](DECISIONS.md#the-product) on 31 December 2026, for the older pages, too. Keep this order.

1. **A heading that says what this version is about,** such as *Seven new apps, from Task Manager to Solitaire*. Below it are one large picture of the desktop and one to three sentences.
2. **In short:** three to five lines, which [a program reads, too](#in-short).
3. **New apps.** They are the headline. Each has a picture, its name in bold, and one or two short sentences about what you can do with it now. If a version has no new app, its biggest change takes this place.
4. **Everything else that is new:** what you can see with a picture in a table with two columns, and small things as short lines below it. Nothing about how it is made.
5. **Download,** the last part and a short one. It has a link to `doma.iso` under this very tag, the warning that the installer erases the whole disk, links to [Installer](INSTALLER.md) and [Status](STATUS.md), the command `sha256sum doma.iso`, and the SHA-256 of the image. For a patch, it is one line with a link to **Download** on the page of the `x.y.0` it belongs to, such as [0.3.0](https://github.com/darkcodi/doma-os/releases/tag/v0.3.0#download) for 0.3.1. If somebody should know something before the update, one more line leads there.

**An `x.y.0` is a big version, and no two of their pages look the same.** Each says why this version is a big one and what its biggest change is, and has a build-up of its own that fits. 0.1.0 shows the first desktop and its apps, 0.2.0 puts the old look beside the new one, and 0.3.0 has a table with what a program could do before and what it can do now.

**Pictures** are real ones of that version, from a [virtual screen](TESTING.md#virtual-screens) of 1920 × 1080 at 150%, with made-up people. System Properties and the free space in Explorer show the computer that the screen runs on, so look at them twice. Only one or two may show the version before, to compare. In the table, a picture is only about 400 pixels wide. So cut out the window or the menu that it is about, three units wide and two high. They are saved as WebP without loss, or as PNG, below 300 KB each.

### Preparing a release locally

Keep the candidate on this PC until the owner asks for the release. No GitHub draft, tag or release upload. Keep ordinary work on `main` and its finished programs separate.

1. **For a patch**, set the version in the new list of programs. Leave the Cargo workspace version, lock file, schema and both starter files alone for a version bump. **For an installer release**, update the version in `Cargo.toml` and [`nix/starter/doma.toml`](INSTALLER.md#making-an-image), along with `Cargo.lock`, `crates/profile/tests/data/schema.json` and `nix/starter/setup.json`. Change the release link in the candidate README. Change its installer link and the links in [Installer](INSTALLER.md) only for a new installer.
2. Take the pictures, write the page and check it. The `release_pages` test in `doma-fakes` covers the pictures, **In short** and the download links. Commit the changes locally. [Prepare the programs](#preparing-the-programs), commit `nix/archives.json` and check the assembled package from the local archives.
3. Record the version and the exact commit. **For a patch**, and only with explicit permission for the full suite, run `tests/queue.sh nix run .#check-release` on that clean commit. Otherwise report the release checks as pending. The version in `nix/archives.json` decides what it runs. A patch keeps **every** check outside of virtual machines, `finished-programs` included. **For an `x.y.0`**, it runs every VM test after that, three at a time, and shows the log of each one that fails. So leave it pending until the owner [asks for the release](#publishing-a-release).
4. **Only for `x.y.0`**, run `tests/queue.sh nix build --out-link result-image .#image` on that same commit. Then run `sha256sum --check doma.iso.sha256` and `stat --dereference --format %s doma.iso` in `result-image`. The image has to be smaller than 2 GiB, which is 2147483648 bytes, or GitHub doesn't take it. The file with the checksum is only for this check, and nobody publishes it.

**No VM test stands behind a patch.** A change to the boot menu, the disk or the sign-in can reach people in one without having started on a whole system. So [its cheaper tests](../AGENTS.md#which-tests-a-change-needs) have to pass.

If the version or commit changes, prepare and check the new one. The aim is to publish a patch within five minutes once that exact commit is ready. An `x.y.0` takes as long as its checks. Never leave out a check to make the time.

### Publishing a release

**Only when the owner asks**, put the prepared commit on `main`. Check the version and exact commit. For an `x.y.0`, that request is the permission for all VM tests, and nobody asks again. The full suite still needs its own. Do not publish until all [release checks](#preparing-a-release-locally) pass on that commit.

[Upload the programs](#uploading-the-programs) and check all permanent copies before pushing `main`. Push the text and pictures along with that commit. The page reads them from `https://raw.githubusercontent.com/darkcodi/doma-os/main/docs/images/releases/…`. Tag the checked commit and push the tag. Set `version` to the release number without `v` and, for an installer, `installer` to the folder `result-image` from above.

**The page goes to GitHub, and for an `x.y.0` also the image.** These commands compare the list of programs at the tag with the checked one, and put the SHA-256 of the image into the page.

```sh
set -euo pipefail
[[ $(git rev-parse "v$version^{commit}") == "$candidate" ]]
git show "v$version:nix/archives.json" | cmp - "$out/programs.json"
git show "v$version:docs/releases/v$version.md" > "$work/page.md"
files=()
if [[ $version == *.0 ]]; then
  files=("$installer/doma.iso")
  hash=$(sha256sum "$installer/doma.iso" | cut -c 1-64)
  sed -i "s/SHA256-OF-DOMA-ISO/$hash/g" "$work/page.md"
  grep -qF "$hash" "$work/page.md"
fi
gh release create "v$version" --verify-tag --title "Doma OS $version" \
  --notes-file "$work/page.md" "${files[@]}"
```

Check the published tag, page, pictures and links. GitHub works out a SHA-256 of its own for each file. This prints `doma.iso` with the number on the page, and nothing for a patch. Leave earlier release pages, pictures and downloads untouched.

```sh
gh api "repos/darkcodi/doma-os/releases/tags/v$version" --jq '.assets[] | .name, .digest'
```

### After a release

**After every release, including a patch,** update the line in `nix/released.nix` and commit it on `main`. The test of a [real update](TESTING.md#acceptance-tests) starts with the newest release, even when the installer is older. Once the tag and permanent programs are on GitHub, this prints the line.

```sh
tests/nix.sh flake prefetch --json "github:darkcodi/doma-os/v$version" |
  jq --raw-output '"\"github:darkcodi/doma-os/\(.locked.rev)?narHash=\(.hash | @uri)\""'
```

**After an `x.y.0`, the page on `main` gets the SHA-256, too,** in the same commit. Only the page of the newest version may have the word in its place.

```sh
sed -i "s/SHA256-OF-DOMA-ISO/$hash/g" "docs/releases/v$version.md"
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
