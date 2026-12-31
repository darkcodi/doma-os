# Working on Doma

For coding agents and people. This page says where each part of Doma is, how to build it and how to test it. What Doma is and does is in the [docs](docs/README.md), and if the code and the docs disagree, the docs win.

## Rules of the owner

- **Only Rust, only compiled programs.** No JavaScript, no TypeScript and no Python anywhere in this repository. That counts for tests, tools, generators and mock-ups too, and for code that stands as text in another file. Nix files and short shell scripts are the exception. `tests/queue.sh cargo test -p doma-fakes --test only_rust` looks for it. The only JavaScript that stays is one rule in `nix/modules/session.nix`, because polkit reads its rules in nothing else. The owner allows one more exception: the Firefox add-on of [Doma Keys](docs/SECURITY_OPTIONS.md#f-doma-keys), because Firefox takes add-ons in nothing else, and the pages to try it on, with the script that lets Doma look into them. That is for `services/keys-firefox/addon` and `services/keys-firefox/examples` only, and for nothing beside them. Both stay as small as possible, and everything that decides or holds a secret is Rust.
- **A rule belongs into the repository.** When the owner gives one, write it down here or in [Decisions](docs/DECISIONS.md) in the same step, and not into an agent's own memory, where nobody else sees it.
- **Whoever changes how something looks shows options first,** as real pictures of Doma on a page, and the owner chooses. Beside each option stands what speaks for it and against it, and which one you would take and why, so that nobody has to look for that anywhere else. What only brings back the approved design needs no question.
- **Where it fits, include an option close to the original Windows design.** Use Windows 2000, or a later version of Windows when it fits better.
- **Put every question for the owner on a ChatGPT Page, or in a Claude Code Artifact when working in Claude.** This includes decisions that need only words. Show pictures for visual choices. In chat, send only a link to the page or artifact when asking for a decision, without repeating the question or the options.
- **The page with the options has only open questions,** and what is decided leaves it. Each option is a heading, its picture, and right below that its text: what it is, what speaks for it and against it, and whether you would take it. Never all texts first and then all pictures.
- **Small commits on `main`,** one for each finished piece of work. No branch is left over.
- **Several fixes at once: an agent and a worktree for each.** Once a few of them are done, `main` is pushed together with the finished programs, so that the owner can try them soon.
- **No full test suite without the owner’s explicit permission.** This applies to every agent on every computer, also before a merge or a release. A request for a release does not grant it. Run only named, relevant non-VM checks by default.
- **VM tests run only for an `x.y.0` release, once the owner says to release it.** That request permits all of them, so nobody asks again. They run one at a time on the exact commit, `vm-install` included, and all have to pass. A patch, a merge, a push, daily work and the preparation of any release run none. Any other VM test needs the owner’s explicit permission.
- **Check what a script, hook or automated job starts before invoking it.** Never start a full suite or a VM test indirectly or through another agent against the two rules above. They come before every test instruction and example below and in the docs.
- **A VM test takes less than a minute** on a PC that has nothing else to do. It starts each of its machines at most three times, counting restarts and power cuts, and builds no system inside of them: the finished version is on the disk already. What a cheaper test can show doesn't go into one. `vm-install` is the only exception to the minute, and no test has a computer build its own next version. [More](docs/TESTING.md#tests-in-virtual-machines).
- **The agent that the owner talks to only manages.** It merges, pushes, makes releases, runs authorized release checks and talks to the owner. Every other piece of work goes to subagents.
- **Release checks stay required.** Leave them pending until the owner explicitly permits the full suite. Report what is pending and do not release until the checks pass on the exact commit. With permission, run `tests/queue.sh nix run .#check-release`. It runs every check outside virtual machines, and for an `x.y.0` then every VM test. So never start it for an `x.y.0` before the owner says to release.
- **Prepare a release on this PC only** until the owner asks for it. No tag, GitHub draft or release upload. Keep pushing `main` with its finished programs. A different version or commit needs fresh preparation and checks.
- **From 0.2.7 on, only `x.y.0` gets a new installer.** For a patch, skip building, packing and uploading the ISO, checksum, script and both Try Doma packages, even during preparation. Link to the [0.2.6 installer](https://github.com/darkcodi/doma-os/releases/tag/v0.2.6#try-it) until 0.3.0. Verify every permanent archive before tagging and update `nix/released.nix` afterwards. Leave old pages and files alone.
- **Use the [warm Cargo build](docs/DEVELOPMENT.md#finished-programs) for main, every release and every patch.** Keep one clean checkout, the selected Doma Build server, package compiler and linker choices, and no LTO. Run `prepare-programs --all` and commit its complete list as `nix/archives.json`. Use `deliver` to add only changed archives, then `nix/programs.sh --check` before pushing. Keep earlier files intact. Attach the tagged list as `programs.json` to every release. A changed Folder also uses the selected server. Nix assembles the system. Never fall back to compiling the programs with Nix.
- **The owner stopped the 0.2.7 release.** [Decision 17D](docs/DECISIONS.md) excluded focused checks, the full suite and VM tests for that attempt. Do not resume it. A new release needs a fresh request.
- **The page of a release is for people:** *What's new* with screenshots of the biggest changes, then *...and many more!*, and everything technical folded away at the end. [Release pages](docs/DEVELOPMENT.md#release-pages) says how it is made.
- **End only what you started,** by its PID or with the virtual screen that it runs in. Never `pkill`, `killall` or `kill $(pgrep …)`: the owner works on the same computer, and a pattern matches more than you think.
- **The owner tries everything on a real laptop.** Run cheap, named non-VM tests, push and say plainly what nobody has tried.
- **Go easy on the owner's laptop, a ThinkPad T460s, because it is slow.** Never run a whole test suite there, only the new tests for what you changed, by their names. This goes before everything on this page that asks for more. Say what you didn't run.
- **While the owner is brainstorming, answer and change no file.** Write the docs once, when the owner says that it is settled.
- **A safeguard is a default that the owner can change.** No separate step of trust, no confirmation asked twice and no password prompt.
- **Under a deadline, more agents and not less care.** What still doesn't fit is left out, and named.

## Before you change something

- **Read the page about your part**, and use the words of the [glossary](docs/GLOSSARY.md). [Decisions](docs/DECISIONS.md) says what is settled. Something new needs the owner's agreement first.
- **What is on screen comes from [the approved design](design/README.md)** and from [Design](docs/DESIGN.md), down to the [words](docs/DESIGN.md#words-on-screen). Colors, sizes and fonts are in `crates/look/assets/look.toml` and nowhere else.
- **Never test on the desktop you work in.** The tests and `tests/run-screen.sh` make a home folder, a message bus and sockets of their own. Don't start a program of Doma by hand without them.
- **No crate younger than 7 days.** Cargo holds them back. For the fix of a known hole, [write an exception](docs/PROFILES.md#how-old-a-package-has-to-be) instead of turning the rule off with a variable.
- **A change comes with the cheapest test that would have caught the problem.** [Testing](docs/TESTING.md#pick-the-cheapest-test-that-can-catch-the-defect) helps to pick it. Tests wait for events with a deadline and never sleep. What a test starts ends with it, also if it is killed: `crates/fakes/tests/common/ends.rs` has a message bus and a pipe that do.
- **At rest, nothing wakes up.** No polling, no timer that repeats, no frame without a change. See [Performance](docs/PERFORMANCE.md).

## Save tokens

Each step sends your whole conversation again, so a long conversation and many small steps are what costs. The reasons and the numbers are in [Token efficiency](docs/TOKENS_EFFICIENCY.md).

- **Few, large steps.** Several edits and the test run go into one command.
- **Never poll.** Use one command that ends when the thing has happened, or a background command that wakes you.
- **Print little and read once.** `| tail -20`, `--message-format short`, a search before you read.
- **Stop when it works and is tested.** One review round, no polish, no very rare cases.
- **At about 300,000 tokens, hand over.** Commit, write down what is left, and let a fresh agent go on.
- **Heavy commands stand in line.** See [Builds stand in line](#builds-stand-in-line).
- **Before you start other agents,** read [the rules for that](docs/TOKENS_EFFICIENCY.md#rules-for-whoever-starts-other-agents): one job each, shared notes in a file, no duplicates, scripts that watch.

## Tools

`nix develop` has all of them in the right versions, and with direnv, entering the folder is enough.

Without Nix you need the toolchain in `rust-toolchain.toml`, which rustup gets by itself, and the development files of pixman, xkbcommon, libinput, libudev, libseat, libdisplay-info, gbm and PipeWire. Tests also start `git`, `ssh-keygen`, `sshd`, `dbus-daemon`, `dbus-run-session`, `bwrap` (bubblewrap) and `jq`, and those of rooms `unshare`, `xdg-dbus-proxy` and `xwayland-satellite`.

For everything that does need Nix, `tests/nix.sh` takes its place: the same commands, in a container that podman runs without root.

## Builds stand in line

The owner works on this computer while you build. Put `tests/queue.sh` in front of every heavy command: `cargo` with `check`, `test`, `clippy`, `build` or `run`, `tests/stage.sh`, and `nix build`. `tests/head.sh` does that by itself.

```sh
tests/queue.sh cargo test -p doma-build-server --lib -- --exact client::tests::queued_local_build_refreshes_the_whole_worktree
```

- **All agents share one line.** Whoever comes first goes first. It fits the number of places to the computer, and all builds together get at most 90% of the processors and 60% of the memory. What the Nix daemon builds is outside of that limit.
- **Always use the [Doma build server](docs/DEVELOPMENT.md#building-rust-on-another-computer) for every Cargo command it supports.** This applies to every agent and subagent, including when following examples. Run `tests/queue.sh cargo …` with Doma's Cargo launcher first in `PATH`. Use the local or remote server the owner chose. Never bypass it with `DOMA_BUILD_LOCAL`, a direct path to another Cargo or a change to `PATH` unless the owner explicitly asks.
- **Check where the job runs.** Check `command -v cargo` and `doma-build-server status` before building, then verify the job in `doma-build-server history`. If the job can't reach the server or doesn't appear there, report what blocked it. Build server starts off for users. Never turn it on or change their choice for them.
- **Send related tests together.** In one worktree run one command at a time, even with different target folders. Put compatible full test names after `-- --exact`, for example `tests/queue.sh cargo test -p doma-build-server --lib -- --exact client::tests::queued_local_build_refreshes_the_whole_worktree client::tests::queued_remote_build_refreshes_the_whole_worktree`. Keep different features, environments, outputs or required order separate. Use independent worktrees in parallel and check that every requested name ran.
- **Waiting is part of the command.** Start it in the background if your harness ends long commands, and don't start it a second time.
- **Only commands that end by themselves,** because each one keeps its place until then. A session of `tests/run-screen.sh` stays outside.
- **One part of several? Then no Nix from you.** Test that part with named non-VM tests, Clippy and relevant virtual screen cases. Whoever puts the parts together runs the permitted checks once for all.
- **Several agents at once:** each sets a `CARGO_TARGET_DIR` of its own and deletes it at the end. In a shared one, Cargo lets only one of them build. These folders grow to many gigabytes.
- **Several new worktrees with the same dependencies.** Start one needed build or named test early while the others edit. Keep the compiler, linker, features and flags alike where the checks allow it. After success, the other jobs can reuse finished libraries. Keep ready work moving, including warm or unrelated jobs. [How the first build helps](docs/DEVELOPMENT.md#building-rust-on-another-computer).

## Commands for each part

Take the package from the tables below. Avoid `--workspace` while you work, because it compiles everything.

```sh
tests/queue.sh cargo check -p doma-explorer                          # Does it compile?
tests/queue.sh cargo test -p doma-explorer --test model -- --exact NAME  # One named non-VM test
tests/queue.sh cargo clippy -p doma-explorer --all-targets           # No warnings
tests/queue.sh cargo fmt -p doma-explorer
```

## Libraries

| Folder | Package | What it does | Its tests |
| --- | --- | --- | --- |
| `crates/profile` | `doma-profile` | Reads, checks, merges and edits profiles. Files and rules only | Every rule of [Profiles](docs/PROFILES.md), without a desktop. `schema.rs` is the list of settings, and `needs-system.txt` that of the [apps in the system](docs/ARCHITECTURE.md#apps-that-need-a-part-of-the-system), which `nix/catalog/update.sh` writes |
| `crates/snapshot` | `doma-snapshot` | Turns a source into a snapshot, and reads and writes bundles | Hostile sources and archives, with real Git repositories |
| `crates/hardware` | `doma-hardware` | What this computer is and what is built into it, read from `/proc`, `/sys` and the notes of udev. `devices` is the whole list, with drivers and problems. Facts only, no words | A made-up laptop in a folder. The feature `fake` has it for others, too. `tests/queue.sh cargo run -p doma-hardware --example devices` prints those of this computer |
| `crates/archives` | `doma-archives` | Unpacks archives from strangers and packs ZIP files. Explorer runs it in a process of its own, which gives up everything else (`src/limits.rs`) | Hostile archives of every kind, and every byte of small ones changed, all of them within the limits. What a taken-over process tries is in `src/limits.rs` |
| `crates/permissions` | `doma-permissions` | [What an app may do](docs/APP_ISOLATION.md): the rules, and the types that travel between the programs. `Gate` is all that a part of a room knows of the owner. `src/files.rs` says which copy of an answer counts, here or in the profile. **Only add fields, with a default,** because older files and programs read them | Every rule, without a program |
| `crates/permission-windows` | `doma-permission-windows` | What the windows with the answers share: the way to the permission service, changes that aren't applied yet, and the words | A made-up service on a bus of its own. The feature `fake` lends it to Control Panel and Explorer |
| `crates/room-files` | `doma-room-files` | The owner's folders [as an isolated app sees them](docs/APP_ISOLATION_DESIGN.md#files): FUSE, without a library and without root. `src/fs.rs` decides, `src/calls.rs` answers the kernel | A real mount in a user namespace. `tests/attacks.rs` is what an app tries that has read the source, and **a mistake that somebody finds goes there**. `tests/tries.rs` is an app that does things at random. `examples/try.rs` runs a command in it |
| `crates/room-net` | `doma-room-net` | The internet [as an isolated app sees it](docs/APP_ISOLATION_DESIGN.md#internet): a name server, TCP and UDP behind a TUN device. Also the network of the small VM | A real network namespace with a made-up internet, nonsense in packets, and no wakeup at rest. `tests/queue.sh cargo run -p doma-room-net --example room -- curl https://example.org` asks in the terminal |
| `crates/protected` | `doma-protected` | Lets only some programs open some files: small programs in the kernel that decide by themselves (BPF LSM), put together in Rust instruction by instruction, without a compiler for them. For `services/guard`. `src/lib.rs` says how it works, `src/programs.rs` what is refused | `tests/kernel`, only as root in the small machine: every way to a file, a program that isn't what it says, a service that dies, and what it costs. **A new way that somebody finds goes into `ways.rs`, and a new kernel needs all of them** |
| `crates/vm` | `doma-vm` | What the machine of **Open in VM** gets, and the command that starts it. **Nothing of the owner may ever be added there** | Its own. `services/vm` tries the machine |
| `crates/downloads` | `doma-downloads` | Apps that came as an AppImage, a `.deb` or a `.rpm`: unpacks them without running anything of them, and puts them into the Start menu. `src/lib.rs` says where everything is. `services/downloads` is the program for a double click. `nix/rooms/fhs.nix` is the usual Linux that they run in | Made-up files of each kind, hostile and damaged ones, too |
| `crates/protected-windows` | `doma-protected-windows` | What the windows about [protected files](docs/PROTECTED_FILES.md) share, in Control Panel and in Explorer: the way to the guard, the programs with a box for each, and **Allow a program**. The kernel and the rules are elsewhere | Its own. The feature `fake` lends a list that exists only in memory |
| `crates/processes` | `doma-processes` | What runs and what it uses, read from `/proc`, and how a program is ended. Nothing in it waits or repeats | A made-up `/proc`. The feature `fake` lends it to others |
| `crates/who` | `doma-who` | Which programs have started a process, such as `claude › bash › sudo`, whether the owner typed it, and whether it is a real part of Doma. `src/electron.rs` finds apps that run in Electron, and their names. Facts from `/proc` | A made-up `/proc`. The feature `fake` lends it to others |
| `crates/guard` | `doma-guard` | Asks the guard, the service that decides as root what a program may do: the types, the client, and `caller` for other services of root. `src/files` is about [protected files](docs/PROTECTED_FILES.md): `list.rs` says what is protected and who may open it. **Only add fields, with a default** | On a bus of its own. The feature `fake` lends a made-up guard to others, with `fake.files` for protected files |
| `crates/sudo-gate` | `doma-sudo-gate` | The part of `sudo` that asks the guard. A library that `sudo` loads and runs as root, so it uses little and never panics | Its own, and `real_sudo` in `services/guard` |
| `crates/printing` | `doma-printing` | What Doma asks the print service, CUPS: printers, what waits, and what is wrong. `src/window.rs` is how an app opens the print window. IPP over its socket, without its libraries. `src/words.rs` has the sentences, `src/drivers.rs` which printer needs which driver, and `data/models.tsv` the [list](docs/DEVELOPMENT.md#the-list-of-printers) for that | Against a made-up CUPS that is also late, wrong or gone. The feature `fake` lends it to others. `tests/queue.sh cargo run -p doma-printing --example ask -- SOCKET look` asks a real one |
| `crates/mail` | `doma-mail-core` | Gmail sign-in, inboxes, replies and drafts. `src/gmail.rs` talks to Gmail, `src/storage.rs` to Doma Keys and the disk | Private IMAP, SMTP and sign-in tests, including stale messages, a lost connection and competing drafts |
| `crates/build-engine` | `doma-build-engine` | Runs Cargo on the [build server](docs/ARCHITECTURE.md#rust-builds), schedules compilers and records what took time | Its own, and real projects in `services/build-worker/tests` |
| `crates/packages` | `doma-packages` | Finds the owner's projects, which are Git repositories and folders with a lock file, and reads lock files of Cargo, npm, pnpm, uv and pip. Only names and versions, no network. `src/hit` is `doma hit`: [whether a package was ever here](docs/SECURITY.md#was-i-hit), from old lock files, caches, build folders and the Nix store | Made-up home folders, and lock files that are broken or hostile. `tests/hit.rs` has real Git repositories |
| `crates/known-holes` | `doma-known-holes` | Compares lock files with the public list of [RustSec](https://rustsec.org), which it gets and keeps, and has the words for the balloon, the terminal and an agent | A made-up list on loopback, broken archives, hostile entries. `the_real_list` takes the real one, and is ignored without it |
| `crates/pages` | `doma-pages` | Lays a text or a picture out on pages, draws them, and writes them as a PDF with letters that can be searched and copied. Page after page, so a text of 100 MB takes no more memory than its own | Reads its own PDF again. With `DOMA_PAGES=folder` the files stay, for `pdftotext` and `pdftoppm` |
| `crates/key-finder` | `doma-key-finder` | Finds keys and passwords in the bytes of a file, and shows them without giving them away. `src/lib.rs` says what each file does. A new kind of token is a line in `src/shapes.rs`. `src/remembered.rs` keeps marks of keys that the owner is fine with | Made-up keys, examples that are none, hostile files and the time they take. The feature `fake` lends the keys to others, because **no key may stand in the source,** or GitHub refuses the push. `tests/queue.sh cargo run --release -p doma-key-finder --example look -- FOLDER` shows what it finds in a folder. Try that on many projects after a change: false alarms are what makes people turn it off |
| `crates/history` | `doma-history` | Commit, visit, return, push and get changes | Real repositories, and a stop at every step. Takes about two minutes |
| `crates/units` | `doma-units` | The services of systemd: what is there right now, and how one starts and stops. `services.toml` has their plain names and says which ones the system needs. nix/modules/services.nix reads it, too | A made-up systemd on a bus of its own. The feature `fake` lends it to others. `every-service-is-known` in `nix/checks/settings.nix` finds services of NixOS that are missing in the table |
| `crates/secrets` | `doma-secrets` | Encrypts for the key of an installation and for the recovery key | One test needs the program `age`, named in `DOMA_AGE`, and is ignored without it |
| `crates/bus` | `doma-bus` | The D-Bus interfaces and what travels over them | None of its own. The services test it |
| `crates/desktop` | `doma-desktop` | The lines on `desktop.sock`, between the compositor and Doma's programs | Every line there and back, and a stand-in for the compositor |
| `crates/screens` | `doma-screens` | Virtual screens, cases, fixtures and replays | Against `doma-fake-screen`, which stands in for the compositor |
| `crates/pictures` | `doma-pictures` | Asks for pictures from files, small or whole, still or moving, and checks what comes back. Never decode one in an app: `services/picture-reader` does that without rights | Answers that lie. `services/picture-reader` tests the rest |
| `crates/beside` | `doma-beside` | Finds the build that a program belongs to. In a build, `bin` has links, and each program is in a folder of its own | Made-up builds |
| `crates/limits` | `doma-limits` | What a program gives up for good as it starts, with seccomp and Landlock: `only` and `folders` for whoever reads a file from a stranger, and `give_up` for [Doma's own apps](docs/SECURITY.md#domas-own-apps). `src/apps.rs` has the list, which Control Panel shows. **An app that needs a new program names it there** | Each limit in a process of its own that tries to get out |
| `crates/numbers` | `doma-numbers` | Exact numbers for Search and Calculator: how people write them, rounding and roots | Its own |
| `crates/keys` | `doma-keys` | [Doma Keys](docs/DOMA_KEYS.md), as its programs talk about it: entries, messages, who may ask for what (`rights.rs`), who really speaks at a socket (`door.rs`), the words of each question (`uses.rs`), and the client. **Only add fields and messages,** because an older program or add-on may still run | The rules of the socket, and that no copy of a value stays in memory. The feature `fake` is a whole Doma Keys in memory for others, and `doma-fake keys` brings it onto a virtual screen. `doma-fake keys-wish lock` lets something happen in it |
| `crates/key-programs` | `doma-key-programs` | How `ssh`, `git`, `gh`, `cargo` and any command get what Doma Keys keeps, and how it moves out of their files and back. `src/lib.rs` says what each file does. **`src/github.rs` stands between a program that may lie and GitHub:** what it reads has to be what GitHub gets | Real `ssh`, `sshd` and `git` with made-up keys. `services/keys/tests/ssh.rs` has the agent with real questions, and somebody who types in a real terminal. A stop at every step of a move. Requests that say two things at once are in `src/github.rs`, and **a new trick goes there** |
| `crates/vault` | `doma-vault` | The entries of Doma Keys on the disk: earlier values, sealing, and bringing two computers together. `src/lib.rs` says what each file does | Two computers with real Git, a hostile carrier, a repository that somebody has mixed up at random (`tests/lies.rs`), and a power cut after each file (`src/cuts.rs`). `services/keys/tests/travel.rs` has the same with the real service, and `services/profile-service/tests/carrier.rs` with the profile service between them |
| `crates/key-import` | `doma-key-import` | Reads what 1Password, browsers and other password managers have saved, `.env` files and SSH keys, for Doma Keys. **`src/reader.rs` has a program of its own do that,** `doma-key-reader`, which gives up everything else first. | Made-up exports of every kind, real keys of `ssh-keygen`, and hostile files against the real program. Windows that use it read with `reader::testing` |
| `crates/one-password` | `doma-one-password` | [Doma Keys and 1Password as the same](docs/DOMA_KEYS.md#inside-the-same-as-1password): `src/look.rs` is one look, `src/merge.rs` one entry and one item, without a network and without files. `src/app` asks the app of 1Password on this computer, which is the first way. `src/hidden.rs` starts `op`, the second one, with arguments that nobody can read in `/proc`. **Every change with `op` goes through that**, because JSON would delete a passkey. The feature `fake` has a made-up `op` with an account in a folder, and a made-up app (`app::fake::MadeUp`), each with a phone that changes things | `tests/look.rs` has every way in which two sides become different, and at last a phone, a PC and a laptop at random. **What somebody finds goes there.** `tests/app_look.rs` runs all of it again through the app. `tests/by_app.rs` has what goes wrong with an app, and programs that lie. `tests/official.rs` lets 1Password's own library talk to the made-up app, and is ignored without it. **None may ever look for the real app,** because it would ask the owner. `DOMA_SEEDS=3000` tries more. `tests/recorded.rs` compares the made-up `op` with 74 commands of the real one. Nothing here ever signs in to 1Password |
| `crates/addon-signing` | `doma-addon-signing` | Has Mozilla sign the Firefox add-on of Doma Keys. A tool for releases, in no system. Only the owner [starts it](docs/DEVELOPMENT.md#the-add-on-of-doma-keys) | The whole way against a made-up Mozilla |
| `crates/loose-keys` | `doma-loose-keys` | [Keys that lie around](docs/SECURITY.md#keys-that-lie-around): finds them, keeps the list and moves them into Doma Keys. `src/way.rs` has the table with what each program needs afterwards, and who moves which kind: this crate, `crates/key-programs`, or the window of Doma Keys. **No key may get into the list, a log or an error,** and none goes out of a file before Doma Keys has it | Made-up homes with every kind, hostile files, and a stop at each step of a move. The feature `fake` lends its home and its Doma Keys to others |
| `crates/layouts` | `doma-layouts` | Keyboard layouts: their names, what each key writes, the picture of that, and choosing one. All of it comes from xkeyboard-config | Its own, with the layouts of this computer |
| `crates/download` | `doma-download` | Fetches one file whose size and checksum are known, in as many attempts as it takes. For the installer and Try Doma | `lightweight.rs` in `crates/installer` and `download.rs` in `apps/try` have servers that break off and lie |
| `crates/log` | `doma-log` | What every program of Doma writes about itself: each calls `doma_log::start`, or the toolkit does. In the journal, each line has its level in front | Its own |
| `crates/look` | `doma-look` | Colors, sizes, fonts, icons and wallpapers as data | Draws every icon |
| `crates/pointers` | `doma-pointers` | The pointers, pixel by pixel. The compositor shows them, Mouse Properties lists them, and its program makes a theme of them for other apps. Also the rings that show where the pointer is | Reads the theme as an app does |
| `crates/project-starts` | `doma-project-starts` | [What a project starts](docs/SECURITY.md#projects-of-somebody-else) without saying so: `src/lib.rs` says which file finds what. Also whose project it is, the answers, and blocking. **Only what really starts belongs in there.** Try a new entry with a made-up project first | Made-up projects of each kind, damaged and hostile ones, too. `services/project` tests the whole way |
| `crates/splash` | `doma-splash` | Draws the screen for the passphrase of the disk and the boot menu of an image, and the pictures and letters for `crates/boot-menu`, while Doma is built. In no system. `nix/splash` has the script that puts the pictures together | Draws all of them |
| `crates/tunes` | `doma-tunes` | The sounds of Doma, worked out from numbers while Doma is built: no recordings, and none of anybody else. `src/bells.rs` has what plays for each event. The files are beside the programs, and the session manager plays them | Length, loudness, clicks, whether chords fit, and whether a question can be told from a mistake. `tests/queue.sh cargo run -p doma-tunes -- measure` prints all of it, and `write FOLDER` writes files to listen to |
| `crates/boot-menu` | `doma-boot-menu` | The [menu with the versions](docs/ARCHITECTURE.md#how-a-computer-starts) before the start. The firmware starts it, and it hands over to systemd-boot, whatever happens. `prepare-firmware` checks or builds it for a release. `nix/boot-menu/install.sh` puts it on the disk and takes it away. The names come from `services/activation-helper/src/names.rs` | What it decides and draws, without a firmware, and compared with `doma-splash`. `tests/queue.sh cargo test -p doma-fakes --test boot_menu` lets the power fail at every step of `install.sh`. `vm-boot-menu` starts it, `vm-boot-fallback` breaks it, and in `vm-boot-hang` it hangs. These three run only for an `x.y.0`, so the cheaper tests have to pass for every change here |
| `crates/small-vm` | `doma-small-vm` | Runs the tests that need real drivers and services in a virtual machine with this computer's kernel, without Nix: `displays` for the compositor, `services` for `doma-platform`, `groups` for `doma-session-manager`, `doma-watcher` and `on_time` of the compositor, `passwords` for the way of a new password in `doma-lock`, `files` for `doma-protected` or whatever else needs root, systemd and real drives with Btrfs and ext4. Only `files` runs on a computer with NixOS so far, where the others miss what they expect in `/usr`. `src/main.rs` says how | Those tests |
| `crates/toolkit` | `doma-toolkit` | Controls, layout, text and windows for every app | Without a display. `crates/toolkit-tests` (`doma-toolkit-tests`) tries it in the real compositor |
| `crates/switches` | `doma-switches` | The kernel's switches for radios, `/dev/rfkill`, and `fake::Kernel`, which stands in for them | None of its own. `doma-platform` and `doma-radio-keeper` test it |
| `crates/platform` | `doma-platform` | Wi-Fi, Bluetooth, sound, power, drives, sign-out, Tailscale | One contract for the stand-in and for a mock of the real service |
| `crates/updates` | `doma-updates` | The app catalog and newer versions. `src/flathub.rs` has `flatpak` get apps from [Flathub](docs/APP_ISOLATION.md#from-flathub), and checks them with `data/flathub.gpg`. `src/flathub/newer.rs` finds newer versions of them. **That key ends on 14 June 2027** | Recorded package lists of nixpkgs. Add `--features make` to test how the catalog is made, too. `services/profile-service/tests/flathub.rs` has a stand-in for `flatpak` |
| `crates/preview` | `doma-preview` | Talks to QEMU, for the tests in virtual machines | None of its own. `crates/machines` and `crates/small-vm` use it |
| `crates/installer` | `doma-installer` | Checks, partitions and installs | On files instead of disks |
| `crates/dev` | `doma-dev` | `doma dev`: from a failing case to a verified commit | Small real repositories, in sandboxes |
| `crates/fakes` | `doma-fakes` | `doma-fake`, which stands in for the root helpers, the prompt, greetd and, as far as apps need it, Nix on a virtual screen, and tests the scripts in `tests/`, `nix/programs.sh`, `nix/boot-menu/install.sh` and `nix/modules/root-reset.sh`. `tests/only_rust.rs` refuses files and calls of other languages, `tests/release_pages.rs` reads the pages of releases, and `tests/links.rs` follows every link in the docs | On a bus of its own |
| `crates/machines` | `doma-machines` | Tests of whole systems in virtual machines, and what they share. `crates/inside` (`doma-inside`) is the program that they have inside of the machines | The tests themselves, see [below](#the-system-in-virtual-machines) |

## Services

| Folder | Package | What it does | Its tests |
| --- | --- | --- | --- |
| `services/build-server` | `doma-build-server` | The server, its commands and the Cargo launcher `doma-cargo`. Sends missing files, brings results back and keeps the reports. `src/young.rs` lets in [the exceptions](docs/SECURITY.md#no-package-younger-than-7-days) for young crates | [Two computers on loopback](docs/TESTING.md#remote-rust-builds), with separate homes, worktrees and target folders. `crates/dev/tests/remote.rs` tries a sandboxed task |
| `services/build-worker` | `doma-build-worker` | Runs the tools inside a build's sandbox. The code is in `crates/build-engine` | Real Cargo builds, caching, cancellation, tests and measurements |
| `services/profile-service` | `doma-profile-service` | The only program that writes a profile. It also gets [the apps](docs/ARCHITECTURE.md#the-app-layer): `src/sets.rs` is what is on the disk, `src/apps.rs` the jobs. `src/notes.rs` says which system and which apps each version had. `src/flathub.rs` and `src/downloads.rs` have the apps that aren't from nixpkgs. `src/start.rs` runs before anybody signs in, as `doma-profile-service arrive`. **A mistake there is a computer with the wrong apps or settings** | The real program on a bus of its own, with a stand-in for Nix in `tests/common/bin/nix`. `answers` has the real permission service beside it, and needs a whole-package test run, which requires explicit permission. `real_sets` takes the real one, and is ignored without it |
| `services/session-manager` | `doma-session-manager` | Starts the parts of a session and keeps them running. [HANDOVER.md](services/session-manager/HANDOVER.md) is its contract with the compositor. `src/power.rs` decides what the lid, the keys for power and an empty battery lead to, and `src/apps.rs` which app runs in a room | The real program with made-up parts, and a made-up logind, UPower and power-profiles-daemon |
| `services/activation-helper` | `doma-activation-helper` | Root. Prepares and switches systems | Stand-ins for Nix, systemd and NixOS |
| `services/folder-helper` | `doma-folder-helper` | Root. Keeps folders across restarts | Real mounts in a user namespace, and a stop at every step. Takes about three minutes |
| `services/guard` | `doma-guard-service` | Root. Decides [what a program may do with the owner's consent](docs/SECURITY.md#becoming-root): asks in a window that no program can click in, remembers what is allowed for a while, and keeps the log. `src/lib.rs` says what each file does. `src/files` is about [protected files](docs/PROTECTED_FILES.md) and has a list of its own. **Nothing in there may end the service** | The real program with a stand-in for the window. `tests/real_sudo.rs` has the real `sudo` in the small machine and says how to run it, and `vm-guard` has all of it. `vm-guard-attacks` has programs that try to get around it. `tests/kernel.rs` has the real kernel and crashes in the small machine, and `vm-protected` a whole system. **Whether the owner has typed something** is decided in `src/typed.rs` alone, and others ask it with `doma_guard::typed_part` |
| `services/radio-keeper` | `doma-radio-keeper` | Root. Remembers which radios are off, and turns them off again at the next start. Takes no requests | A made-up kernel, NetworkManager and BlueZ. `vm-radios` tries the real ones |
| `services/starts` | `doma-starts` | Root. [Puts away what would start by itself](docs/SECURITY.md#nothing-starts-by-itself) from the home folder, before the sign-in, and brings it back. Root never opens a file in the home folder: a process with the rights of the owner does (`src/hand.rs`). **A program that starts others and has settings in the home folder belongs into `src/places.rs`**. `src/shells.rs` is for the guard: whether a shell has read something that nobody has allowed | Made-up home folders with every place and with hostile files, a stop at every step, and callers that lie. `vm-starts` has the real systemd |
| `services/picture-reader` | `doma-picture-reader` | Decodes one picture without any rights, and ends. Knows all formats. Its feature `heic` can be left out | Every format, broken files, and breaking out of its cage. `testing` lets the tests of other packages read pictures. `vm-pictures` tries it on NixOS |
| `services/firefox-look` | `doma-firefox-look` | Links Doma's two style sheets into every profile of Firefox, and ends. What somebody has put there stays | The real program on made-up home folders. `vm-third-party` takes one look at a real Firefox |
| `services/push-check` | `doma-push-check` | Looks for keys in what a push sends away, and asks before one leaves. The program is a `pre-push` hook that `nix/modules/git.nix` puts into `/etc/gitconfig`, and `services/profile-service` uses the library for its own pushes. `src/lib.rs` says what each file does. **If something in it fails, the push goes on** | `tests/push.rs` pushes real repositories with the hook in a system-wide configuration. Scripts stand in for SSH, the window and Notepad, so nothing leaves |
| `services/keys` | `doma-keys-service` | [The service of Doma Keys](docs/DOMA_KEYS.md#inside), a system user of its own. Opens with the sign-in, and has the passwords of apps. **A mistake there locks somebody out, or gives a password away** | `tests/service.rs`: the sign-in, the lock, a new password and every way in which its files can be broken, with a made-up guard and something that holds files as systemd does. `tests/one_password.rs`: the same as 1Password, with a made-up app of it, also on two computers and with a stop at every step. `tests/apps.rs`: the Secret Service on a real bus, and `src/old.rs` has files that oo7's own library has written. `trial/box` runs Chromium, Signal and others against `examples/apps.rs`. `trial/try.sh` starts a small NixOS with the real PAM, greetd and systemd, and `vm-keys` all of Doma. `vm-keys-trouble` breaks it there. **Whoever changes `service.rs`, `slots.rs` or `nix/modules/doma-keys.nix` runs `try.sh`** |
| `services/keys-firefox` | `doma-keys-firefox` | The add-on for Firefox (`addon/`) and the program that carries its messages | What a field is for, which entry belongs to which site, and passkeys. The other half is `services/keys/src/firefox.rs`, with tests that lie. `examples/try.sh` tries the add-on in a real Firefox on a virtual screen, step by step, and `examples/room/room.sh` in a room. Its head says how to start it, and nothing starts it by itself. **Whoever changes `addon/` runs it.** Only `addon/` and `examples/` may have JavaScript. **Each change of the add-on needs a signature of Mozilla, a change in Rust doesn't** |
| `services/keys-github` | `doma-keys-github` | Between `gh` and GitHub, as a system user of its own: adds the token to a request that the owner allows. The code is in `crates/key-programs/src/github.rs` | The real program with a made-up GitHub and a made-up Doma Keys. `tests/gh.rs` says how the real `gh` and a real keyring run in it, because the build server has neither. `trial/machine.nix` is a small NixOS with the real units, guard, service and `gh`. **Whoever changes `nix/modules/doma-keys-commands.nix` starts it** |
| `services/keys-1password` | `doma-keys-1password` | Between the service and 1Password, as a system user of its own: talks to its app or starts `op`, and does what the service says. `src/link.rs` is `doma-keys-link`, which runs as the owner and only makes the connection to the app. **What a change tells `op` goes through `Hidden`,** because everybody can read arguments | `tests/op.rs`: every job with a made-up `op`, and that nobody sees a secret. `tests/whole.rs`: the real service in front of it. `examples/try_op.rs` tries the real `op` without an account. **Whoever changes `src/run.rs` or `nix/modules/doma-keys-1password.nix` runs `services/keys/trial/try.sh` with `one-password.nix`** |
| `services/keys-commands` | `doma-keys-commands` | Small programs that others start by their name: `cargo-credential-doma`, `git-credential-doma`, `doma-key-look`, with which the guard reads as the owner what Git is about to do, and `doma-key-move` for the token of `gh`. **The last one may open a protected file, so it must never say what is in it** | The real `cargo publish` and the real `git` against made-up servers. `tests/move.rs` |
| `services/watcher` | `doma-watcher` | Notices apps that are stuck, lowers their priority and says so. Lets the apps that somebody sees go first (`src/first.rs`). `src/judge.rs` is what counts as stuck | Made-up numbers for `judge`. `tests/groups.rs` runs the real program with the real systemd in the small machine |
| `services/start-words` | `doma-start-words` | Root. Says what the start of the computer waits for, if that takes long and `nix/splash/steps.toml` has no words for it | Made-up units |
| `services/project` | `doma-project` | Asks before a project of somebody else starts something. `src/main.rs` says who starts it and when. `doma-claude-policy` answers Claude Code at each start, and `doma-script-shell` runs the scripts of npm and pnpm. **A mistake there stands in the way of Git, the shell and Claude Code,** so whatever fails lets them go on. `nix/modules/projects.nix` connects all of it | The real Git and bash in a made-up home folder, with a script in place of the window |
| `services/room` | `doma-room` | [Runs an app in a room of its own](docs/APP_ISOLATION_DESIGN.md) and holds what it wants. `src/lib.rs` says which process does what. `src/programs/` holds programs, `src/outside/` brings others and opens links, `src/sound/` has the microphone and the camera, and `src/etc.rs` and `src/bus.rs` are the short lists of what gets in | Real rooms. They need user namespaces, `/dev/net/tun`, `/dev/fuse` and Nix, and **skip themselves with one line where those are missing**. Build the probe first: `tests/queue.sh cargo build -p doma-room --example probe`. `DOMA_USUAL_LINUX` names what `nix/rooms/fhs.nix` makes, for the test with a download. `nobody_gets_out` in `tests/rooms.rs` tries to get out, and whatever you let into a room belongs in there |
| `services/permissions` | `doma-permission-service` | Keeps the answers, has the owner asked, and shows the balloon about an old no. `services/profile-service/src/answers.rs` brings them into the profile. `src/lib.rs` says what each file does. `src/before.rs` is which apps were there before isolation, and **it runs only once on each computer** | The real program on a bus of its own, with callers that lie, vanish and come together. `tests/attacks.rs` is what an app tries with the questions |
| `services/lookout` | `doma-lookout` | Looks after the owner's files once a day, and ends again. A subcommand for each look, started by `nix/modules/lookout.nix`. `src/lib.rs` has what they share: balloons with buttons that work after the program has ended, what was said already, and the clipboard | Its own |
| `services/app-proxy` | `doma-app-proxy` | Keeps third-party apps connected while the compositor is replaced. With `--room`, it is the way of one isolated app to the compositor | A scripted compositor and app. `compositor/tests/rooms.rs` has the rest |
| `services/portal` | `doma-portal` | What third-party apps ask of a desktop: file dialogs, settings, sharing a window. `src/rooms.rs` finds out which isolated app asks, and what it may, and `src/service/secret.rs` gives it a key for its passwords | The real portal on a bus of its own, with the compositor in memory |
| `services/vm` | `doma-vm-app` | `doma-vm` starts the small machine for one downloaded app, and `doma-vm-init` is the first program in it | `tests/machine.rs` starts the real one. It needs `/dev/kvm` and what `nix/vm-guest` makes, and says how to get that |
| `services/downloads` | `doma-downloads-app` | The program `doma-downloads`: `open FILE` asks whether to open it in a VM, and opens it | None of its own. `crates/downloads` and `services/profile-service/tests/downloads.rs` test what it does |
| `services/key-helpers` | `doma-key-helpers` | `doma-aws-key` and `docker-credential-doma`, which give AWS and Docker a key out of Doma Keys. The one for Git is in `services/keys-commands` | None of its own. `crates/loose-keys/tests` has what they say and what they get |
| `services/login-service` | | Empty, because greetd does its job. Not in the package | |

The helpers that run as root treat every request as hostile. A change there needs a test with a caller that lies. **The same goes for everything that an app in a room can send:** files, packets, commands, windows and messages.

## Compositor and command line

| Folder | Package | What it does | Its tests |
| --- | --- | --- | --- |
| `compositor` | `doma-compositor` | Windows, input and displays | Headless, with small Wayland apps. `rest` counts wakeups, `pictures` compares pixels |
| `cli` | `doma-cli` | The command `doma` | The real command with a real profile service, and `doma-fake-screen` for `doma screen` |

## Apps

What an app decides is in its library and is tested without a window. How it looks and answers is tested with the toolkit's harness, also without a display. Such a test also fails if a window it shows has [a mistake in its layout](docs/TESTING.md#the-layout-review) at any scale.

| Folder | Package | What it is |
| --- | --- | --- |
| `apps/explorer` | `doma-explorer` | Explorer: folders and **Keep after restart**. With `--desktop`, the wallpaper and the icons on it |
| `apps/settings` | `doma-settings` | Control Panel. A page about devices uses `crates/platform`. `src/pages/display.rs` is Display Properties with its four tabs, `src/pages/saver` the one for the screen saver, and `src/pages/power` Power Options |
| `apps/software`, `apps/updates` | `doma-software`, `doma-updates-app` | Software installs apps. [Doma Update](docs/DESIGN.md#doma-update) manages updates in one window. Its `src/source.rs` handles source changes and Folder comparisons |
| `apps/changes` | `doma-changes` | Your changes: activate, commit, push, get |
| `apps/history` | `doma-history-app` | Going back and forth between versions |
| `apps/about` | `doma-about` | System Properties: what this computer is, which Doma build and profile run, and the way to get everything back from your repository. `src/sheet.rs` has the tabs. It was called About Doma, and `about` is still its name in profiles and on the bus |
| `apps/calculator` | `doma-calculator` | Calculator, as in Windows 2000. Its cases are in `src/model/tests.rs` |
| `apps/minesweeper` | `doma-minesweeper` | Minesweeper, as in Windows 2000. Its rules are in `src/game.rs`, without a window. `--seed 1` always gives the same board |
| `apps/solitaire` | `doma-solitaire` | Solitaire, as in Windows 2000. Its rules are in `src/game.rs`, without a window. `--seed 62` always gives the same cards, and `--play` does moves first. The courts and backs are drawings in `assets`, and `src/faces.rs` puts each card together |
| `apps/notepad` | `doma-notepad` | Notepad: a text in a window. `src/lib.rs` says what each file does. The text itself is `Paper` in `crates/toolkit/src/text_input`, which stays quick with 100 MB |
| `apps/paint` | `doma-paint` | Paint, as in Windows 2000. `src/lib.rs` has a map of it. `examples/measure.rs` counts the work of its frames on a picture of 3840 x 2160 |
| `apps/terminal` | `doma-terminal` | Terminal: a shell in a window. `src/lib.rs` says what each file does. `src/who.rs` finds root and other computers. What `vim`, `htop` and others have written is in `tests/recordings`. `src/risk.rs` finds out whether a paste runs something from the internet, and **a command that asks wrongly or doesn't ask goes into the tables in `src/risk/tests.rs`** |
| `apps/devices` | `doma-devices` | Device Manager: every device with its driver, and what is wrong with it. `crates/hardware` finds that out |
| `apps/services` | `doma-services` | Services: what systemd runs, and starting and stopping it. `src/lib.rs` says what each file does. On a virtual screen, `doma-fake systemd` stands in for systemd |
| `apps/known-holes` | `doma-known-holes-app` | Known holes: packages in the owner's projects that are on the public list. The balloon of the daily look opens it. `services/lookout/src/holes.rs` does the work |
| `apps/keys` | `doma-keys-app` | [Doma Keys](docs/DOMA_KEYS.md), the window. `src/lib.rs` says what each file does, and `src/part.rs` what each of its smaller windows is. It has a value for a minute at most (`src/values.rs`). On a virtual screen, `doma-fake keys` has the entries of the approved pictures, and `doma-fake keys-wish lock` lets something happen, and `doma-fake keys-wish "1password asks"` something about 1Password (`src/one_password.rs`) |
| `apps/keys-desk` | `doma-keys-desk` | What Doma Keys shows on the desktop: the list at a field in Firefox, the window for a passkey, and balloons, such as the one that 1Password waits for somebody. It never gets a value |
| `apps/loose-keys` | `doma-loose-keys-app` | Keys in your files: what `crates/loose-keys` has found, and where it goes |
| `apps/printers` | `doma-printers` | Printers: the folder, **Add Printer**, what waits for each, and its properties. `src/driver.rs` has the pages for a printer that needs a driver, and `src/bring.rs` gets it. `src/lib.rs` says what each file does. On a virtual screen, `doma-fake cups` has the printers, and `doma-fake cups-wish empty canon` lets something happen |
| `apps/print` | `doma-print` | The print window that Notepad, Paint and Picture Viewer share. They start it as a program of its own with `doma_printing::window::show`. `src/lib.rs` says what each file does |
| `apps/mail` | `doma-mail` | [Mail](docs/DESIGN.md#mail). Only `src/worker.rs` talks to Gmail. `src/reply.rs` keeps the draft while you type |
| `apps/builds` | `doma-builds` | [Build Monitor](docs/DESIGN.md#build-monitor). Control Panel opens **Build server** with `--settings`. `src/report.rs` compares two runs |
| `apps/events` | `doma-events` | Event Viewer: the journal, line by line. `src/lib.rs` says what each file does. On a virtual screen it shows a made-up journal |
| `apps/viewer` | `doma-viewer` | Picture Viewer: one picture and a row of buttons. `src/lib.rs` says what each file does |
| `apps/snipping` | `doma-snipping` | Snipping Tool. `capture.rs` uses the portal to take pictures, `marks.rs` keeps the annotations without changing the original, and `canvas.rs` draws the selection and editor |
| `apps/tasks` | `doma-tasks` | Task Manager. `src/app.rs` says when it looks, `crates/processes` reads the numbers. As root, with `--end`, the program ends what belongs to root |
| `apps/taskbar`, `apps/search`, `apps/notifications` | `doma-taskbar`, `doma-search`, `doma-notifications` | Parts of the desktop that are always there: the bar with the Start menu and the tray, Search, and the balloons. `apps/taskbar/src/program.rs` finds the program of an app or of a window, for the properties of apps, too |
| `apps/confirm` | `doma-confirm` | Asks when a program from outside Doma wants a change |
| `apps/ask` | `doma-ask` | [The window of an app's first start, and every question](docs/DESIGN.md#a-question-about-an-app) what an app may do. `src/lib.rs` says what each file does. `src/words.rs` makes names, addresses and commands of strangers safe to read, and `src/sheet.rs` says what each button answers |
| `apps/question` | `doma-question` | [The windows that ask](docs/DESIGN.md#a-program-that-wants-root) before a program becomes root, uses a key, or starts something of a project. `src/lib.rs` says who starts it, and each kind of question has a file in `src/kinds`. `examples/picture.rs` saves a picture of one |
| `apps/greeter`, `apps/lock` | `doma-greeter`, `doma-lock` | Signing in and unlocking. They share the card with the password. `apps/lock/src/scene` draws what shows while nobody is there, and `tests/queue.sh cargo run --release -p doma-lock --example scenes -- FOLDER` saves the pictures and says how long each took |
| `apps/welcome` | `doma-welcome` | The first sign-in |
| `apps/installer` | `doma-installer-app` | The window around `crates/installer` |
| `apps/try` | `doma-try` | Try Doma: starts Doma out of another Linux, and isn't in Doma itself. `src/lib.rs` says what each file does. **Never run its last step, or anything of `src/power.rs`, on a computer that somebody works on:** it ends all programs. Tests have stand-ins, and on a virtual screen it only pretends. `doma-try secure-boot` shows one of its made-up computers there |

Eight packages end in `-app`, because a library already has the name. Their programs are called `doma-updates`, `doma-known-holes`, `doma-loose-keys`, `doma-history`, `doma-installer`, `doma-downloads`, `doma-vm` and `doma-keys`.

## See it run

Two scripts put a whole desktop together and start it, without a monitor and without Nix:

```sh
tests/stage.sh target /tmp/doma-build                 # Compiles, and makes a folder like the real package
tests/stage.sh target /tmp/doma-build doma-fake doma-session-manager doma-compositor doma-profile-service doma-explorer
tests/run-screen.sh /tmp/doma-build -- busctl --user list      # One command in a session of its own
tests/run-screen.sh /tmp/doma-build                   # Until Ctrl+C. Prints its bus, sockets, home folder and log
```

- `stage.sh` names the programs that nobody has written yet, and those that don't compile.
- `run-screen.sh` starts with a fixture from `tests/fixtures`, and nothing is left when it ends. `--keep` leaves its files and log.
- In there, `doma-fake` stands in for the activation helper, the folder helper and the prompt, and for Nix when an app comes or goes. It writes what it was asked to `~/.local/state/doma/fake-calls.jsonl`. A `fake.toml` beside that lets the next build or a certain app fail or take longer, see `crates/fakes/src/wishes.rs`. The folder `store` of the screen takes the place of `/nix/store`. The guard is the real one without root, which [stops nobody by itself](docs/TESTING.md#virtual-screens). `doma-fake keys` has the entries of the pictures, and `doma-fake keys-real` is the real service of Doma Keys, empty and open.

With `doma screen` you also see what is on the screen and act on it, and `doma test` runs a case. [Testing](docs/TESTING.md#virtual-screens) describes both.

```sh
/tmp/doma-build/bin/doma screen create look --build /tmp/doma-build --fixture temporary-home
/tmp/doma-build/bin/doma screen destroy look
tests/queue.sh cargo run -p doma-cli -- test --source . --screen --case explorer.persistence
```

## Which tests a change needs

Select named non-VM tests for the changed package and its users. `cargo tree --workspace -i doma-profile --depth 1` lists users. [tests/map.toml](tests/map.toml) covers dependencies Cargo cannot see. The VM tests in the table [run for an `x.y.0`](#rules-of-the-owner) and not for the change, so everything beside them has to pass.

| Changed | Also do |
| --- | --- |
| A setting in `crates/profile/src/schema.rs` | `DOMA_WRITE_SCHEMA=1 cargo test -p doma-profile schema`, and the module in `nix/modules` that uses it |
| A method in `crates/bus` | Add, never rename or remove: an older program may be running. The same for the lines in `crates/desktop` and `crates/screens/src/protocol.rs` |
| What gets into a room, `services/room` or `nix/modules/rooms.nix` | `tests/queue.sh cargo test -p doma-room --test rooms`, and see that it wasn't skipped. For an `x.y.0`, `vm-rooms` |
| Who may become root, `services/guard`, `crates/who`, `crates/sudo-gate` or `nix/modules/guard.nix` | `tests/queue.sh cargo test -p doma-guard-service -p doma-who`. Only with explicit permission, `real_sudo` in the small machine. For an `x.y.0`, `vm-guard` and `vm-guard-attacks`. **A way around it that somebody finds goes into one of these** |
| Who gets the clipboard, the screen or the keys, or the layer `ask` in the compositor | `tests/queue.sh cargo test -p doma-compositor --test rooms --test desktop` |
| A new program | It is in the package by itself, but belongs into `PROGRAMS` in `services/build-server/src/folder/recipe.rs`, or nobody can [prepare the finished programs](docs/DEVELOPMENT.md#finished-programs). `services/session-manager/session.toml` says when it starts. For a name on the bus, add it to `onDemand` in `nix/package.nix` and to `tests/stage.sh` |
| What the kernel refuses, `crates/protected`, or a new kernel in `flake.lock` | `tests/queue.sh cargo test -p doma-guard-service --lib -- files::`. Only with explicit permission, `doma-small-vm files` with `crates/protected/tests/kernel` and with `services/guard/tests/kernel.rs`, about four minutes together. For an `x.y.0`, `vm-protected` |
| A new crate | Put it into one of the folders above and add it here |
| nixpkgs in `flake.lock`, or an app that needs a part of the system | `nix/catalog/update.sh`, see [Development](docs/DEVELOPMENT.md#when-nixpkgs-moves) |
| How a set of apps is made, `nix/app-set` or `nix/modules/apps.nix` | The checks `app-set` and `settings`, and for an `x.y.0` `vm-switch`. A set that comes out otherwise has to be made anew on every computer |
| What happens between the menu before the start and the sign-in | `tests/queue.sh cargo test -p doma-profile-service --test arrive --test notes`, the check `units`, and for an `x.y.0` `vm-commits` |
| What happens to the Nix store after a power cut, `nix/modules/store.*` | The check `whole-store`, and for an `x.y.0` `vm-apps` |

## The system, in virtual machines

**A full suite needs the owner's explicit permission, and VM tests [run only for an `x.y.0`](#rules-of-the-owner),** one at a time. On a computer without Nix, write `tests/nix.sh` instead of `nix`. Only `nix run .#vm` does not work that way, because it opens a window.

```sh
nix run .#check                                       # Everything: format, clippy, tests, modules and VMs. The last one only counts before a push
nix build .#checks.x86_64-linux.settings              # The NixOS modules, without a VM
nix build .#checks.x86_64-linux.vm-kept               # One VM test: nix/tests/kept.nix
nix run .#vm                                          # A Doma computer to look around in
```

| Folder | What is there |
| --- | --- |
| `nix/package.nix` | The programs and what is beside them |
| `nix/own.nix` | The nixpkgs that the programs are made with: always the one in this repository's `flake.lock`, whatever a profile has |
| `nix/app-set` | The maker of the [sets of apps](docs/ARCHITECTURE.md#the-app-layer). It goes into the store by itself, so nothing in it may need another file of Doma |
| `nix/modules` | What a profile becomes on NixOS. `apps.nix` brings the maker into each system, and `arrival.nix` has the unit that goes to a chosen version before the greeter |
| `nix/rooms` | The usual Linux that apps from downloaded files expect around them. `apps.nix` brings what makes it into each system, and it comes with the first such app |
| `nix/vm-guest` | What the small machine of **Open in VM** is made of: kernel, crosvm, the program that shows its windows, libraries. `nix build .#vm-guest` makes it |
| `nix/catalog` | The list of all apps for Software, and that of the apps that need a part of the system. `update.sh` makes both |
| `nix/firefox` | How Firefox gets the look, made from `look.toml`: preferences for a policy, and style sheets. Nothing in it changes Firefox itself |
| `nix/try` | Packs `apps/try` for other Linux systems, as `.deb` and AppImage. The check `try-doma` does that with a file that is no image, and starts the program without a Nix store |
| `nix/programs.sh` | **`--check` before every push of main** checks the committed list, source and files on GitHub. Only an explicit legacy tag uses the old cache. See [Finished programs](docs/DEVELOPMENT.md#finished-programs) |
| `nix/programs.json` | Only for legacy sources. Remove it in the same commit as the first complete `nix/archives.json`. Keep old tags and downloads intact |
| `tools/programs` | Separate Rust workspace. `prepare-firmware` checks or builds the boot menu, `prepare-programs --all` builds and packs the system, `doma-programs` verifies the files and `deliver` checks and adds missing archives. [Local test](docs/TESTING.md#testing-an-app-archive) |
| `nix/archives.json`, `nix/archives/` | The complete list of programs and how Nix checks and assembles them. Archives stay in `programs`, `programs-2` and so on. Attach the tagged list as `programs.json` to the [release](docs/DEVELOPMENT.md#publishing-a-release) |
| `nix/repository.nix` | The repository whose finished programs a computer trusts. A fork changes this line |
| `nix/released.nix` | The last release, for `vm-real-update`. **After every release,** this line [changes](docs/DEVELOPMENT.md#release-pages) |
| `nix/checks`, `nix/tests` | What `nix run .#check` runs. Each file in `nix/tests` is a VM test named `vm-<file>`: its machines, and `test` with the name of what happens on them, a file in `crates/machines/src/tests`. Apps have `app-set` and `units` in the first folder, and `vm-switch`, `vm-apps` and `vm-commits` in the second. `vm-real-update` is the only one in which two versions of Doma meet: it goes from the last release to this source and back, while windows are open |

## Several agents in one folder

- **Commit with `tests/commit.sh`.** It takes exactly the files you name, even if others have staged something, and one commit at a time: `tests/commit.sh -m "Refuse import cycles" crates/profile/src/load.rs`. A file is committed whole, so look at its diff first if somebody else works on it too.
- **Before using `tests/head.sh`**, check which tests it would start. [The rules](#rules-of-the-owner) for full suites and VM tests count there, too.

## Before you commit

1. Run the relevant named non-VM checks and Clippy. Report any pending checks.
2. One commit for each piece of work. The message says what changed, as in *Refuse import cycles*.
3. If you changed what a page of the docs says, change that page too.
