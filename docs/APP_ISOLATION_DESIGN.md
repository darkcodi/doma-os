# App isolation inside

How [app isolation](APP_ISOLATION.md) could work, part by part, and how to build it. **Decided** marks what the owner agreed to. Everything else on this page is a **proposal** that nobody has tried, or an open question.

## Where to begin

Written on 28 December 2026 for an agent that has only this repository.

1. **Read, in this order:** [AGENTS.md](../AGENTS.md), [App isolation](APP_ISOLATION.md), this page, [the options](APP_ISOLATION_OPTIONS.md) if you wonder why, then [Testing](TESTING.md) and [Development](DEVELOPMENT.md).
2. **What is there:** the [app layer](FAST_CHANGES.md), the other half of version 0.3.0. **Check that it is on `main`:** `docs/ARCHITECTURE.md` then has a section *The app layer*. On the day this was written, it was still on the branch `app-layer`. If it isn't there, ask the owner. **Of isolation, nothing is started,** only the [mock windows](../crates/toolkit/examples/app_permissions.rs).
3. **First step:** [the prototype](#the-prototype). If it fails, plan again and tell the owner. After it, [the parts](#the-work) are built side by side.
4. **How to work:** the agent that the owner talks to only manages, and subagents do the work. Before anything visible changes, the owner sees options as pictures and chooses. The other rules are in AGENTS.md.
5. **Tools:** `tests/queue.sh` in front of every heavy command. `crates/small-vm` for real kernels, but see below.

**Building on Doma itself has never been tried.** Until now, Doma was built on Fedora, with Nix in a container. On Doma:

- `nix develop` takes the place of `tests/nix.sh`, and `nix build .#checks.x86_64-linux.vm-…` runs tests in virtual machines, which need KVM.
- **The desktop that you work in is the running Doma.** Never test on it, only on [virtual screens](TESTING.md#virtual-screens) and in VMs.
- **`crates/small-vm` will probably not run there.** It takes the kernel from `/lib/modules/…/vmlinuz` and shares `/usr`, which is how Fedora is laid out and not NixOS. This is from reading the code. Adapt it, or use the VM tests.

## What it builds on

| Part | Where | Used for |
| --- | --- | --- |
| A sandbox with [bubblewrap](https://github.com/containers/bubblewrap), so far for agents | `crates/dev/src/sandbox.rs` | The room |
| A systemd scope for each app, `app-doma-<name>-<pid>.scope` | `services/session-manager/src/groups.rs` | Knowing which app a process belongs to |
| Dialogs for files, sharing one window, the clipboard | `services/portal` | File › Open, screen, clipboard |
| A window that asks the owner | `apps/confirm` | The questions |
| A Wayland socket for sandboxed apps, without Doma's private protocols (`wp_security_context_v1`) | `compositor/src/thirdparty/sandbox.rs` | The room |
| A root helper that mounts | `services/folder-helper` | A model for the helper that isolation needs |
| Sets of apps, made by Nix | The app layer | What to mount into a room |
| Tests with real kernels and services | `crates/small-vm`, `nix/tests` | Everything that needs root |

## The parts

### The room

Each app runs in a sandbox of its own, made with bubblewrap:

- A home folder of its own. Yours isn't in it.
- Of the Nix store, only the app's own closure. Nix knows it exactly. So other programs of the system aren't there at all.
- The message bus through a filter, so that it talks only to the few services it needs, as in Flatpak.
- PipeWire with a security context.
- A seccomp filter.
- The compositor's socket for sandboxed apps.

**Open:** browsers and Electron apps make a sandbox of their own with user namespaces, inside of ours. Whether that works has to be tried.

**Open:** where the home folders of apps are. Doma erases at each start what nobody keeps, so they have to be among what is kept.

### Files

Linux has no finished way to ask at the moment when an app opens a folder. [One was proposed](https://lwn.net/Articles/1012939/) for the kernel in 2025, and as far as we could find on 27 December 2026, it isn't in there. **The prototype compares two ways:**

| | `fanotify` with permission events | A FUSE folder in between, as Android has it for shared storage |
| --- | --- | --- |
| Holds an app that opens a file or folder | Yes | Yes |
| Sees deleting, renaming, listing | **No** | Yes |
| Sees writing through memory (`mmap`) | No | It sees the flags of the open |
| Root | Needed | A helper to mount |
| Speed | Costs nothing once a folder isn't watched any more | Passthrough, since Linux 6.9, keeps reading and writing fast |
| The [audit](FILE_HISTORY.md) and a copy before the first change | No | Possible |

With `fanotify`, it could go like this: the app sees your folders read-only. A small helper with root watches them as this app sees them. At the first open, the app waits and Doma asks. After a yes, the folder is opened for writing and no longer watched. After a no, the app gets an error, as with any file it may not read. Read-only at first, because otherwise an app could delete or rename without a question.

**Questions for the prototype:** what apps do while they wait, what they do after a no, and whether an app can learn the names of files without opening them. A wait also needs a time limit, and a plan for an app whose window freezes meanwhile.

**Taking a right back** has to work at once. A file that is already open stays open, so Doma has to restart the app, and say so.

### Internet

- A network namespace for each app.
- **Without internet, the app finds no connection,** as in GrapheneOS, and not a refusal. So it doesn't crash.
- Answers for names need Doma's own answer to the DNS questions of that app. An address that is reached only by its number shows as a number, also when the app asks a DNS server of its own.
- **Devices at home** are a right of their own (**decided**).
- Opening a link in another app can carry data out, so it is a question (**decided**).
- **Open:** what forwards the traffic out of the namespace, and how a connection is held while its question is open. Holding is better than refusing: many apps don't try again.

### Other programs

- What came with the app runs in the same room and may start (**decided**). What isn't in the closure isn't there.
- `fanotify` with `FAN_OPEN_EXEC_PERM` can hold a program before it starts. So each helper can be **Ask me** or **Don't allow**, and the list in the properties can be filled.
- **Open:** how a program from outside the room is asked for at all, since the app can't see it. Probably through one call of the portal, *start this* or *open this*, which runs it in a room of its own or in the caller's.
- **Open:** a script that an interpreter reads is opened and not started, so `bash script.sh` asks only for `bash`.

### Screen, clipboard, camera, microphone, keys

These go through the portal and the compositor:

- **Screen:** asked each time, or allowed for good (**decided**). One window or the whole screen. A sign in the tray while something is recorded, and a click there ends it. It ends when the screen is locked. Balloons and password windows stay black.
- **Clipboard:** handed over only at a paste. The compositor sees the keys for pasting. A menu that an app draws itself looks like any click, so such apps need another way.
- **Camera and microphone:** one switch turns each off for all apps, and apps then get a black picture or silence.
- **Keys:** only what is typed into the app's own window. Keys that work everywhere need a yes.
- **X11 apps** share one X server and watch each other there, so each gets a server of its own.

### The questions and the answers

- **Questions can't be faked:** Doma draws them above everything, nobody else can cover them or click in them, and the buttons wait a moment. Keys that a program sends don't reach them.
- One question at a time, only from an app with a visible window, and none after a second no.
- A balloon says when an app failed because of an old no.
- **Open:** where the answers are kept. They have to survive a restart, both places that show them read the same ones, and no app may write them. The profile is one candidate, as the only program that writes it is the profile service. Then answers would go back with History, which the owner should decide.
- New messages on the bus are only added, never changed, see [AGENTS.md](../AGENTS.md).

### The VM

- **Decided:** crosvm runs it, it starts in less than a second, and it is gone afterwards. The button is **Open in VM**.
- The windows of its apps stand among yours, through virtio-gpu and Wayland. ChromeOS does that.
- A small kernel of its own, no folder of yours, and no network unless **With internet** is on.
- **Measured on 28 December 2026** on the owner's ThinkPad P1 with Fedora's stock kernel 7.3.10: QEMU (`q35`, 2 processors, 512 MB) took 0.69 to 0.71 s from the command until a tiny first program had run and the machine was off. QEMU's `microvm` machine took 2.7 s with the same kernel. **crosvm itself wasn't measured.**

## What can't be done

- An app can send away whatever it may read, if it also has the internet.
- Terminal and code editors need nearly everything.
- A mistake in Linux can open a room. Only the VM helps there.
- Isolation doesn't stop an app that you allowed. Each switch should say what it doesn't stop.

## The prototype

With a browser, GIMP and a game, on a virtual screen or in a VM. It has to answer:

| Question | Why it matters |
| --- | --- |
| `fanotify` or FUSE? | What can be asked at all, and how fast files are |
| What do the apps do while they wait, and after a no? | Whether the question at the first touch is usable |
| Can an app learn names of files without opening them? | What a no still gives away |
| Do Firefox and an Electron app run in the room, with their own sandbox? | Whether nixpkgs apps can be isolated |
| Can a program be held before it starts, and do the apps bear it? | The questions for programs |
| How quickly does crosvm open a real app? | **Open in VM** (can be a test of its own) |

**If it fails, plan again** before the parts are built.

## The work

The order is **decided**: the prototype, then downloads and apps from Flathub, isolated from the first day, then apps from nixpkgs. The split below is a proposal. Each row can be one agent with a worktree of its own. Agree on the answers and their messages on the bus first, because all rows use them.

| Part | What it delivers | Cheapest test |
| --- | --- | --- |
| Answers | The store, the rules (wildcards, once, until closed, second no), the messages on the bus | Unit tests of every rule, and the real service on a bus of its own with callers that lie |
| Room | Sandbox, home folder, closure, bus filter, PipeWire, seccomp, an X server for each X11 app | A real bubblewrap, as `crates/dev` tests it, with a small program that tries to get out |
| Files | The root helper with `fanotify` or FUSE | Real mounts in the small machine or a VM test, as for the folder helper |
| Internet | Namespace, DNS, devices at home | A VM test with a made-up network |
| Programs | Holding and listing them | A VM test |
| Portal and compositor | Screen, clipboard, camera, microphone, keys, links | The real portal with the compositor in memory, headless compositor tests |
| Windows | First start, questions, properties, Control Panel page, the folder's tab, the balloon | The toolkit's harness with its layout review, then a case on a virtual screen |
| VM | crosvm, its kernel, the windows | A VM test if nested virtualization works, else by hand |

Then, in this order: **put it together and try real apps**, **attack it and repair** (by an agent that didn't write it: getting out of the room, faking or clicking a question, reaching a folder after a no), and **tests of whole systems** (a no holds after a restart, and an app that was allowed everything works as today).

**Estimated for agents,** by the agent that planned it: prototype 1 to 1.5 h, the parts 2.5 to 3 h side by side, putting together and real apps 1.5 to 2 h, attacks and repairs 1 to 1.5 h, tests of whole systems 1 to 1.5 h. Nothing of this was measured, and Flathub, downloads and the VM may well add to it.

**Done when,** from the [roadmap](ROADMAP.md#m13-apps-that-ask): an app that looks into a folder by itself has to wait for the owner's answer, a no holds after a restart, and an app that was allowed everything works as it does today.
