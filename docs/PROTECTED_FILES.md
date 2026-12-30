# Protected files

Every program that you start can read every file of yours. So one bad build script is enough to take your SSH keys along. With protected files, a few places can be opened only by the programs on a short list, and Linux itself refuses everybody else.

The owner chose this on 30 December 2026, by [two pictures](SECURITY_OPTIONS.md#a-protected-files). The first part says what it does for you. [The second](#how-it-works-inside) is for whoever changes it. What was decided along the way without asking the owner is [proposed](DECISIONS.md#protected-files).

## What is protected

| What | Where | Only these may open it |
| --- | --- | --- |
| SSH keys | `~/.ssh`, but not `config`, `known_hosts`, public keys and the like | ssh, with `ssh-add` and `ssh-keygen` |
| GitHub token | `~/.config/gh`, but not `config.yml` | gh |
| Firefox | Its profiles in `~/.config/mozilla` and `~/.mozilla`, and its [room](APP_ISOLATION_DESIGN.md#the-room) | Firefox |
| 1Password | `~/.config/1Password` and `~/.config/op` | 1Password and its command `op` |
| Telegram | `~/.local/share/TelegramDesktop/tdata`, and its room | Telegram |
| Passwords of apps | `~/.local/share/keyrings` | The password store |
| Your own folders, such as Documents | As you choose | Those that you allow |

- **All other programs are refused, without a question:** Claude Code, Codex, `cargo`, scripts, and also what you type yourself in Terminal. Your projects stay open to all of them.
- **You in Explorer may always.** Explorer opens, copies and moves everything. It counts only if your own desktop has started it.
- **Names stay visible.** `ls`, Search and file dialogs show what is in there. Opening, changing, deleting, renaming and new files are refused.
- **Root may always.** So `sudo`, backups that run as root and Doma's own services work as before. [The window for `sudo`](SECURITY.md#becoming-root) is the other half of this.

## When something is refused

A balloon says so: *Refused: your SSH keys. A build script of the project shop wanted to open ~/.ssh/id_ed25519. Claude Code had started cargo there.*

- **Show** opens the list of everything that was refused, in Event Viewer.
- **Allow…** opens one window that asks how far it goes. Nothing is allowed before that.

| Choice | Who gets it | For which programs |
| --- | --- | --- |
| **From now on** | This program, for this one thing, also after an update and on your other computers | Programs that nobody but root can change, so those from nixpkgs |
| **For 4 hours** | This program or whoever started it, with everything that it starts | All |

- **Some programs only get the 4 hours:** those that do whatever they are told or copy any file, such as `bash`, `git`, `node` and `rsync`, because then everybody could use them to get in. The same goes for programs in your own folders, such as an AppImage or your own builds, because every program can change them.
- **A build script has ended** long before you click. So the 4 hours go to Claude Code, or to the tab of Terminal that it all began in. The window says which.
- **500 refusals are one balloon.** A program that goes on trying doesn't get a second one within 10 minutes, and one that goes through many places, such as `grep -r` in your home folder, gets only the first. The list counts all of them.
- **What is allowed for a while** is in **Allowed now**, and can be taken back there. It also ends when the program does.
- **A program that is refused while it saves** still has your text. The old file stays whole, and saving works again after **Allow**.

## The window

**Control Panel › Security › Protected files** has the list. **Add folder…** protects a folder of yours, **Allow a program…** adds a program to the selected line, and **Remove** ends the protection of one. A double-click on a line shows its programs, to take single ones away.

- **One switch turns all of it off:** the box **Protect these files**. From then on everything is as before Doma had this.
- **One of the usual six that you remove** stays in the list and says *every program*. The button is then called **Protect**.
- **The same list is in the properties of a folder** in Explorer, on the tab **Protected**.
- **When you add a folder, Doma suggests programs:** those that have something open in there right now, and Notepad, Paint and Picture Viewer. Explorer needs no entry.
- **Not every folder can be protected.** Your whole home folder, `~/.config` and what Doma itself needs can't, because then nothing would start any more.
- **A folder in a protected folder** can have a list of its own. Then only that one counts for it.

**A double-click in Explorer doesn't allow the app.** If Documents is protected and LibreOffice isn't on its list, LibreOffice is refused there, and the balloon lets you add it once and for all. Doma could allow it silently, but any program can say that it is the one for such files.

## On your other computers

What you change is in your profile, so a second computer has the same list:

```toml
[security]
protected-files = true

[security.protected.ssh-keys]
allow = ["restic:bin/restic"]
refuse = ["openssh*:bin/ssh-add"]

[security.protected.telegram]
open = true

[security.protected."~/Documents"]
allow = ["libreoffice:*"]
```

**A program that edits the profile gets nothing by that.** The copy that counts belongs to root. What the profile makes stricter counts at once. If it opens something, Doma shows one window with all of it, also on a new computer. After **Don't allow**, the profile says again what counts.

## What it doesn't stop

- **Whoever uses an allowed program.** `git push` works for Claude Code, and `gh auth token` prints the token.
- **A program that was written to get around exactly this.** It can start `ssh` with settings of its own, and `ssh` then hands the key to a false agent or prints a part of it. Protected files stop everything that collects files, which is what such attacks have done so far. [Doma Keys](SECURITY_OPTIONS.md#f-doma-keys) closes this, because a key never leaves it.
- **Passwords of apps over the message bus.** Only the files are protected. Every program can ask the password store for each entry, until Doma Keys has taken its place.
- **What isn't on the list,** such as an old `.env` in a project, or other browsers. You can add their folders.
- **What was open before.** A program that has a file open keeps it until it closes it.

# How it works inside

```mermaid
flowchart LR
    program["Any program"] -->|"opens a file"| kernel["Small programs in the kernel<br/>crates/protected"]
    kernel -->|"a note about each refusal"| guard["doma-guard-service, root<br/>services/guard/src/files"]
    guard -->|"which folders, which programs"| kernel
    guard <-->|"os.doma.GuardFiles1"| windows["Control Panel, Explorer,<br/>balloons, profile service"]
    guard -->|"starts"| question["doma-question"]
```

**The kernel decides alone.** `crates/protected` puts small programs into it (BPF LSM), which know the protected folders and the allowed programs. Nobody is asked and nothing waits, so nothing can hang. Opening a file takes about 0.5 µs longer, protected or not, measured in a virtual machine. At rest nothing runs.

| Part | What it does |
| --- | --- |
| `crates/protected` | The programs in the kernel, and telling them what counts. Its tests need root and run in the small VM |
| `crates/guard/src/files` | The list, the rules, the messages, and a made-up guard for tests. **Read it first** |
| `services/guard/src/files` | Root: finds the folders and the programs, keeps the list, collects refusals, asks |
| `services/room` | Tells the guard which app starts in a room |
| `apps/settings`, `apps/explorer` | The window and the tab |
| `apps/notifications`, `apps/question`, `apps/events` | The balloon, the question and the list of refusals |
| `services/profile-service` | Keeps the profile and the guard at the same list |

## Which program it is

A path proves nothing: anybody can have Nix build a package that is called `openssh`, and a program in a user namespace of its own can show any file as its own. So the kernel goes by the file on the disk, and the guard tells it which files those are. A file in `/nix/store` counts if its names fit the list **and** its folder is real. One of these is enough:

1. It belongs to a system that root has installed.
2. Nix has it from a cache that root trusts: `ca` is empty and `ultimate` is false. This holds for `nix develop`, `nix run` and older versions. Signatures in the database of Nix prove nothing, because anybody can add one.
3. Root works out the path of the app from the running system's own list of apps. This is for the few that are built here, such as those that aren't free software.

The guard looks for them when it starts, after each new system or set of apps, and when a package with a name on the list comes into the store. So nobody waits while a program starts.

- **A list names programs without a version:** `openssh*:bin/ssh`, `libreoffice:*` for a whole package, `app:flathub.org.mozilla.firefox` for an app in a room that isn't from nixpkgs.
- **What an allowed program starts gets nothing.** The right belongs to the file that runs.
- **Foreign code takes the right away.** If something is loaded into an allowed program that doesn't come from a real folder in the store, as with `LD_PRELOAD`, it goes on as an ordinary program. The guard looks at such a folder at once, and one that is real doesn't count as foreign any more.
- **Nobody but root can look into an allowed program,** as a debugger does. This includes your own `strace ssh`.
- **Explorer and the profile service count as processes,** not as programs, because anybody can start a second Explorer on a screen of their own. They call `here`, and the guard checks that the session or systemd has started them. What they start gets nothing, but for copies of themselves.

## Apps in rooms

The home of Firefox in its room belongs to Firefox as a whole. Programs in a room can't be told by their files, so the room counts as one: `doma-room` tells the guard which app and program it starts, before it makes the room. If the program is a real one from the list, everything in this room may open what the app may.

- **`doma-room` itself is protected** like an allowed program, and has to run with tools and settings of the system only. Otherwise somebody could start it with a tool of their own.
- **Another program doesn't get into the room** while it may open something. `doma-room run --app firefox -- something-else` is refused with a sentence.
- **Your own protected folders** need two things: the app is on the list, and its [own answers](APP_ISOLATION.md) allow the folder. `doma-room` opens the files for it, and a balloon names the app and not `doma-room`.
- **Flathub and downloads** count by their ID. That is weaker, because their files belong to you, and other programs can change them.

## The list and who may change it

`/var/lib/doma/guard/files.json` is the copy that counts. It has only what differs from `USUAL` in `crates/guard/src/files/list.rs`, so a new Doma can add to that. Everything that can change it is a `Step`, and `Step::opens` says which ones open something.

- **A step from Control Panel or Explorer counts at once,** if the guard finds that it is the real one. For everybody else, it asks the owner.
- **`settle` brings the profile and this list together.** The guard keeps what the profile said the last time, and only what has changed in there since is a wish (`Rules::wishes_of`). So a profile that hasn't heard of a click yet takes nothing back. Steps that open nothing count at once, all others after one question. If nobody answers, the profile stays as it is, and the question comes again at the next sign-in.
- **`allow` always asks,** whoever calls it. The window belongs to a user of its own, and takes only a real keyboard and mouse.

## What happens when

| When | Then |
| --- | --- |
| A folder isn't there yet | The guard waits for it to come, and protects it within milliseconds. What somebody has opened in there until then stays open to them |
| A folder is renamed or deleted | Only Explorer, root and allowed programs can. Explorer sends `Step::Move`. Otherwise the line stays and waits for the folder |
| Somebody renames a folder above it, such as `~/.config` | It is refused. Otherwise nobody would find the protected one at the next start |
| A drive with a protected folder is taken out | The line stays. When the drive is back, the folder is protected right after that, and may be open for a moment before |
| Firefox makes a new profile | It is protected from the first moment, because the folder with all profiles is |
| A folder is kept or no longer kept after restarts | The folder helper makes a new one, and the guard protects that |
| A file has a second name elsewhere | The guard finds those when it starts and protects them, too |
| The guard hangs, crashes or is updated | Nothing changes. systemd holds the programs in the kernel meanwhile |
| The guard is stopped or fails for good | Everything is open again, so nobody is locked out |
| A new kernel doesn't take the programs | Nothing is protected, and the window says so and why |
| A computer gets this with an update | The six usual things are protected from then on. Nobody can know who opened them before, so the list has to be right |
