# Protected files

Every program that you start can read every file of yours. So one bad build script is enough to take your SSH keys along. With protected files, a few places can be opened only by the programs on a short list, and Linux itself refuses everybody else. This stops programs that collect files. [It doesn't stop](#what-it-doesnt-stop) one that has an allowed program do the work.

The owner chose this on 30 December 2026, by [two pictures](SECURITY_OPTIONS.md#a-protected-files). The first part says what it does for you. [The second](#how-it-works-inside) is for whoever changes it. What was decided along the way without asking the owner is [proposed](DECISIONS.md#protected-files).

## What is protected

| What | Where | Only these may open it |
| --- | --- | --- |
| SSH keys | `~/.ssh`, but not `config`, `known_hosts`, public keys and the like | ssh, with `ssh-add` and `ssh-keygen` |
| GitHub token | `~/.config/gh`, but not `config.yml` | gh |
| Firefox | Its profiles in `~/.config/mozilla` and `~/.mozilla`, and its [room](APP_ISOLATION_DESIGN.md#the-room) | Firefox |
| 1Password | `~/.config/1Password` and `~/.config/op` | 1Password and its command `op` |
| Telegram | `~/.local/share/TelegramDesktop/tdata`, and its room | Telegram |
| Passwords of apps | `~/.local/share/keyrings`, where they were before [Doma Keys](DOMA_KEYS.md#sign-in-lock-sign-out) | The password store, and the part of Doma that hands them over |
| Your own folders, such as Documents | As you choose | Those that you allow |

- **Two parts of Doma Keys may open what they move:** its window your SSH keys and the token of `gh`, and `doma-key-move`, which `doma keys move gh` starts, only that token. Neither says a value to whoever has started it. `doma` itself isn't on the list, because it shows any file.
- **All other programs are refused, without a question:** Claude Code, Codex, `cargo`, scripts, and also what you type yourself in Terminal. Your projects stay open to all of them.
- **You in Explorer may always.** Explorer opens, copies and moves everything. It counts only if your own desktop has started it.
- **Names stay visible.** `ls`, Search and file dialogs show what is in there. Opening, changing, deleting, renaming and new files are refused.
- **Root may always.** So `sudo`, backups that run as root and Doma's own services work as before. [The window for `sudo`](SECURITY.md#becoming-root) is the other half of this.

## What the log shows

In **Event Viewer** open **Protected files**. If Claude Code starts `gh` and the guard lets it open `~/.config/gh/hosts.yml`, the line says **Allowed**. It says who started the program even when no question was needed. **Properties** shows what the program wanted to do and whether the program was on the list or the process had permission. **Filter** can look for the agent in the chain of programs.

- **Allowed** means that the guard let the operation through. The file system can still say no. The log counts checks such as opening, creating and deleting a file. It cannot tell how many bytes a program read from an open file. A name left open to everybody and what root does without a check are outside this list.
- Repeated checks of the same kind on the same file by the same process are counted together for half a second. Separate invocations get separate lines. Only refusals can bring a balloon.
- Your answer to **Allow…** has a line of its own. For use of a key, including **Always**, see **Log** in [Doma Keys](DOMA_KEYS.md#always). A program can use a key without opening its file.
- The guard keeps allowed uses separately, for at most half a year or 4 MB, so they cannot push out your answers or refusals. It saves names and paths, never file contents or command arguments. A line says how many checks were missed if too many arrived together. If recording is unavailable, protection still works. Earlier systems did not record these uses.

## When something is refused

A balloon says so: *Refused: your SSH keys. A build script of the project shop wanted to open ~/.ssh/id_ed25519. Claude Code had started cargo there.*

- **Show** opens the list of everything that was refused, in Event Viewer.
- **Allow…** opens one window that asks how far it goes. Nothing is allowed before that.

| Choice | Who gets it | For which programs |
| --- | --- | --- |
| **From now on** | This program, for this one thing, also after an update and on a new installation | Programs that nobody but root can change, so those from nixpkgs |
| **For 4 hours** | This program or whoever started it, with everything that it starts | All |

- **Some programs only get the 4 hours:** those that do whatever they are told, such as `bash`, `git`, `node` and `scp`, because then everybody could use them to get in. In `electron` and `gjs` run many apps, which can't be told apart. In its [room](APP_ISOLATION_DESIGN.md#the-room), such an app is known, and Obsidian can be allowed from now on. Programs in your own folders, such as your own builds, only get the 4 hours, too, because every program can change them.
- **A backup** such as restic, rclone or rsync can be on the list, because at night nobody is there to click. But it copies files to anywhere, for everybody who starts it, and the window says so. Backups that run in Python, such as Borg, only get the 4 hours. A backup that runs as root needs nothing.
- **One window for all of it.** If the same program was refused at other things lately, each of them has a box in there.
- **A build script has ended** long before you click. So the 4 hours go to Claude Code, or to the tab of Terminal that it all began in. The window says which. They never go to the desktop itself. If only that is left, there is no **Allow…**.
- **500 refusals are one balloon.** A program that goes on trying doesn't get a second one within 10 minutes, and one that goes through many places, such as `grep -r` in your home folder, gets only the first. The list counts all of them. Several programs in the same moment are one balloon, which names them.
- **What brings no balloon** is only in the list: a new file that somebody wanted to make beside your keys or in the profile of Firefox, and parts of Doma that work by themselves, such as Search. Doma's own windows get a balloon like any other program. If the same program then opens a key, that is a line and a balloon of its own.
- **Allow... is in the list, too,** for the selected line: in the menu **Action**, with a right-click and in its properties. It is there for as long as the guard remembers the refusal, so until it starts anew.
- **What is allowed for a while** is in **Allowed now**, and can be taken back there. It also ends when the program does.
- **A program that is refused while it saves** still has your text. The old file stays whole, and saving works again after **Allow**.
- **After the update that brings this,** one balloon says once that these things are protected now. A backup that runs as you misses them from then on.

### When `ssh` itself is refused

Doma has to be sure that it is the real `ssh`, and that nothing else runs in it. If it can't be, the balloon says why, and only the 4 hours help:

| Why | Where that happens |
| --- | --- |
| It runs in a container of its own | Distrobox, a dev container, VS Code in a Linux of its own (`vscode-fhs`), a sandbox that an agent has made |
| It runs with code from somewhere else | `LD_LIBRARY_PATH` leads to conda or to your own build. Libraries from nixpkgs are fine, as in `nix develop` |
| It was built on this computer | A project changes openssh, or takes a program from nixpkgs that isn't free software |
| Another program looks into it | `strace -f git push`, or a debugger. It starts and works, only without your keys |

## The window

**Control Panel › Security › Protected files** has the list. **Add folder…** protects a folder of yours, **Allow a program…** adds a program to the selected line, and **Remove** ends the protection of one. A double-click on a line shows its programs with a box for each, to take single ones away. [Design](DESIGN.md#protected-files) has the pictures.

- **One switch turns all of it off:** the box **Protect these files**. From then on everything is as before Doma had this.
- **One of the usual six that you remove** stays in the list and says *every program*. The button is then called **Protect**.
- **The same list is in the properties of a folder** in Explorer, on the tab **Protected**.
- **A single file can be on the list, too.** [Keys in your files](DESIGN.md#keys-in-your-files) has **Protect the file…** for that, with the programs that need it. If one of them can't be on a list, such as `git`, the window says so before you click on **OK**: it is refused until you allow it for 4 hours. A file that every shell or every Git reads can't be protected, such as `~/.bashrc`. Take the key out of it instead.
- **When you add a folder, Doma suggests programs:** those that have something open in there right now, and Notepad, Paint, Picture Viewer, Snipping Tool and the print window. Explorer needs no entry.
- **Not every folder can be protected.** Your whole home folder, `~/.config` and what Doma itself needs can't, because then nothing would start any more. A folder that another program shows can't either, such as one of `rclone mount`, and none on NFS. The line says so.
- **Allow a program… takes the one that runs in the end.** Chromium is only a small script around the package `chromium-unwrapped`, so that package gets onto the list. A program that is written in Python or for a shell, such as `yt-dlp`, only gets the 4 hours, and the window says why.
- **If a folder is a link,** as with settings in `~/dotfiles`, what it leads to is protected. If it leads somewhere else later, both are, and the line says so: any program can change a link. If that was you, take the line off the list and protect it again. A link into a folder that has a list of its own changes nothing there.
- **A folder in a protected folder** can have a list of its own. Then only that one counts for it.

**A file that you pick in Doma's file dialog is open to the app that asked,** until that app ends. So you can attach a PDF from a protected Documents in Firefox, although Firefox isn't on the list. It counts only if you have picked it yourself, in a dialog on your own desktop. To save a new file there, the app has to be on the list.

**A double-click in Explorer doesn't allow the app.** If Documents is protected and LibreOffice isn't on its list, LibreOffice is refused there, and the balloon lets you add it once and for all. Any program can say that it is the one for such files, and any program can have Explorer open something.

**What Explorer extracts from a protected archive** lies beside it. If that place isn't protected, such as for a single file, Explorer asks each time, also if a double-click usually extracts at once. If something else has got the name of the archive meanwhile, it isn't extracted.

**No program can open what was [cleared away](DESIGN.md#explorer) at a restart.** Only your click in Explorer brings back or erases what is protected, or a folder that has something protected in it, such as `~/.config`. If there is a new folder of that name by then, the old one comes back beside it, as `~/.ssh 2`. That one isn't protected, so move what you need into the right one.

**What you delete in Explorer stays protected in the Trash,** with the same list, until you empty it or put it back. That also goes for a protected folder in the one that you have deleted, and for the Trash of a drive, however often you take that out.

## In your repository

A [file that you include](PROFILES.md#files-in-your-repository) is copied into `~/.config/doma`, where every program can read it, and into your repository. Doma does that by itself, and what it copies stands in your profile, which every program can edit. So for protected files, a line in the profile isn't enough:

**After your click, a program that reads the key of this computer can open the encrypted copy.** That key lies in `~/.local/state/doma`, and every program of yours can read it. With it, a program can also let a computer of somebody else into your repository's encrypted files for good, and Doma doesn't show that anywhere yet. So encryption keeps out whoever has only your repository, and no program on this computer. If that is too many, leave the file out. SSH keys and tokens are better in [Doma Keys](DOMA_KEYS.md).

- **Only an encrypted copy, and only after your click.** Choose **Include in repository** for the file or the protected folder in Explorer. **Encrypted** is ticked already. Without encryption, nothing is copied. A line that somebody has written into the profile copies nothing, and `doma include` in a terminal only writes such a line.
- **An entry for a folder around it leaves it out.** With `~/.config` in your repository, everything in there comes along except `~/.config/gh` and the other protected folders. Each of those needs a click of its own. What is open to everybody, such as `~/.ssh/config`, is copied as before.
- **Your changes says what stays out,** in one sentence with the way to change that.
- **Nothing from the repository is written into a protected folder without you.** There are four ways: getting your setup back, your recovery key, **Get changes** in Your changes, which names each protected file before you click and brings only the content that was there at that moment, and **Earlier versions** in Explorer. **Undo** in Your changes also works for a file that you have included with a click. A program that asks for the same gets a no, and changes that come by themselves wait for you.
- **What the repository has at the first look counts as yours.** That look is right after the installation, or after the update that brings this, and there is one on each computer. Your recovery key opens those files later, and none that somebody has added since.
- **Links, second names and the Trash change nothing.** What counts is where a file really is.
- **A protected file can't be your wallpaper, a sound, a certificate or your photo,** because its copy would lie in the profile without encryption. Copy it to another folder in Explorer first.

**After the update to 0.3.0,** encrypted copies that you had before stay in your repository as they are, and a new computer gets them back. They don't follow the file any more until you turn **Encrypted** off and on again for it in Explorer, once on each computer. Your changes says so as soon as the file is another one than its copy. A copy without encryption from before stays, too, until you take it out or turn on **Encrypted**. Earlier versions of your repository keep it in any case.

## In your profile

The list is `protected-files.toml`, in the folder of this computer, beside [what each app may do](PROFILES.md#what-each-app-may-do). It has only what differs from the six above, so most computers don't have the file.

```toml
# Which files only some programs may open. Doma writes this.

[ssh-keys]
refuse = ["openssh*:bin/ssh-add"]

[telegram]
open = true

["~/Documents"]
allow = ["libreoffice:*", "restic:bin/restic"]
```

`on = false` in the first line turns all of it off.

- **A program that edits the file gets nothing by that.** The copy that counts belongs to root. What the file makes stricter counts at once. If it opens something, Doma shows one window with all of it. After **Don't allow**, the file says again what counts.
- **A new installation** gets the list from here, and asks once about what it opens.
- **Going back in History leaves it as it is,** as with the answers about apps. So nothing opens again, and nothing asks.
- **What can't be protected is left out,** such as `~/.config`, and so is a program that only gets the 4 hours.
- **It is a file and no part of `doma.toml`,** because an older Doma refuses keys that it doesn't know. The switch is in it, too: a visit to an older version would turn everything off otherwise.

## What it doesn't stop

- **Whoever uses an allowed program.** Claude Code can run `git push`. The guard records the [protected file checks](#what-the-log-shows) that it allows, but it cannot tell what a program did with the contents.
- **A program that was written to get around exactly this.** An allowed program does what it is told, whoever starts it, and Linux doesn't look at how that was. Somebody else can start `ssh` with settings of their own, and it signs with your key for them or hands it to a false agent. They can start Firefox so that their program controls it. **So your SSH keys are only safe from such a program in [Doma Keys](SECURITY_OPTIONS.md#f-doma-keys),** because a key never leaves it. Protected files stop everything that collects files, which is what such attacks have done so far.
- **Passwords of apps over the message bus.** Only the files are protected here. [Doma Keys](DOMA_KEYS.md) answers on the bus, and gives an app only what it has saved itself. Every other program needs a click.
- **What isn't on the list,** such as an old `.env` in a project, or other browsers. You can add their folders.
- **A key with the name of something that stays open** in `~/.ssh`, such as `config-work` or one that ends in `sock`. Give it another name.
- **Copies.** What you copy from Documents to a USB drive is open there.
- **A folder that isn't kept any more.** Any program can change your profile, and which folders you keep is in there. After a restart, a protected one can then be under **Cleared away**, where nobody but you gets at it, until its days are over. Those are in your profile, too.
- **What was open before.** A program that has a file open keeps it until it closes it.
- **A program that asks for a file as if it were another app.** The file dialog can only be sure who asks if that app is [isolated](APP_ISOLATION.md). What you pick is open to whoever has asked, until that program ends.
- **What an allowed program moves away itself.** Whoever may open your Documents may also give the folder another name. After the next start of the computer, nobody finds it there. Only Explorer says where it is now.
- **Another folder in front of one of your own.** A program can have a file system of its own shown in place of a folder of yours. The real one stays protected until the guard starts anew, and then nobody sees it. For the usual six, the old protection stays for as long as that lasts.
- **Somebody who only wants to annoy you.** Any program can make `~/.ssh` a link to your projects, if you have no keys there. Then only `ssh` may open them, until you take the line off the list.
- **A folder that is swapped at the right moment.** Some parts of Doma may open protected files, such as the one that looks after your profile. They look first where a file really is. For a few of Doma's own files, a short moment is left between that look and the opening.
- **What you haven't read.** **Get changes** names each protected file before you click, and not what is new in it. If a newer version comes while the window is open, your click gets that one.
- **The first moment after you sign in.** Until the guard has answered Explorer once, Explorer extracts a protected archive without a question.
- **More than 64 folders deep** in a protected folder, a file is open to all. Only you and allowed programs can make so many.
- **An older version of Doma** that you visit in History, if it doesn't have this yet. Everything is open during that visit.

**Small things that work differently:**

- What looks through your files by itself leaves out what is protected: [Known holes](DESIGN.md#known-holes), [Keys in your files](DESIGN.md#keys-in-your-files) and the [question about a new project](DESIGN.md#a-new-project), which says *Doma can't read* where a file would start something. So they say nothing about projects in a protected folder. No balloon comes because of them.
- `sed -i` on `~/.ssh/config` fails, because it makes a new file beside it. Editors work.
- `ssh-copy-id` needs `-f`, because it tries to open the private key.
- A job in the background that has lost the program that started it doesn't have the 4 hours any more.
- If an allowed program crashes, the system may not be able to write a report about it.

# How it works inside

```mermaid
flowchart LR
    program["Any program"] -->|"opens a file"| kernel["Small programs in the kernel<br/>crates/protected"]
    kernel -->|"separate notes for allowed and refused operations"| guard["doma-guard-service, root<br/>services/guard/src/files"]
    guard -->|"which folders, which programs"| kernel
    guard <-->|"os.doma.GuardFiles1"| windows["Control Panel, Explorer,<br/>balloons, profile service"]
    guard -->|"starts"| question["doma-question"]
```

**The kernel decides alone.** `crates/protected` puts small programs into it (BPF LSM), which know the protected folders and the allowed programs. Nobody is asked and nothing waits, so opening a file never hangs. It takes about 0.5 µs longer, protected or not, measured in a virtual machine. At rest nothing runs.

**It knows which program opens a file, and nothing more.** It doesn't read the words that a program was started with, its environment, or who is at the other end of its sockets. Whoever wants to promise that needs another place for it.

| Part | What it does |
| --- | --- |
| `crates/protected` | The programs in the kernel, and telling them what counts. Its tests need root and run in the small VM |
| `crates/guard/src/files` | The list, the rules, the messages, and a made-up guard for tests. **Read it first** |
| `services/guard/src/files` | Root: finds the folders and the programs, keeps the list, collects refusals, asks |
| `services/room` | Tells the guard which app starts in a room |
| `crates/protected-windows` | What the window and the tab share: the list with the boxes, and the window that picks a program |
| `apps/settings`, `apps/explorer` | The window and the tab |
| `apps/notifications`, `apps/question`, `apps/events` | The balloon, the question and the list of refusals |
| `apps/taskbar` | Wakes the program with the balloons, which ends when nothing is on the screen. It only says that there is something new |
| `services/portal` | Tells the guard which files were picked in the file dialog. `dialogs/ask.rs` says why an answer is the owner's |
| `services/profile-service` | Keeps the profile and the guard at the same list, and [asks before it copies a file](#in-your-repository) |

## Which program it is

A path proves nothing: anybody can have Nix build a package that is called `openssh`, and a program in a user namespace of its own can show any file as its own. So the kernel goes by the file on the disk, and the guard tells it which files those are. A file in `/nix/store` counts if its names fit the list **and** its folder is real. One of these is enough:

1. It belongs to a system that root has installed.
2. Nix has it from a cache that root trusts: `ca` is empty and `ultimate` is false. This holds for `nix develop`, `nix run` and older versions. Signatures in the database of Nix prove nothing, because anybody can add one.
3. Root works out the path of the app from the running system's own list of apps. This is for the few that are built here, such as those that aren't free software.

The guard looks for them when it starts, after each new system or set of apps, and when a package with such a name comes into the store. **It does the same for the libraries that these programs need,** by their names, such as `openssl`. So `ssh` works at once in a dev shell with an openssl of its own. Everything in the running system counts, too, and so do your apps, each of them if it is real: a browser loads the driver of the graphics card only once it runs. What is proven once is written down in `/var/lib/doma/guard`, because a folder in the store never changes. If a program is refused and turns out to be the right one a moment later, there is no balloon.

- **During an update, the new `doma-firefox-look` can start while the old guard still runs.** Before it opens a profile, it waits until the kernel knows that copy of the program and the old protection has let go, or until Firefox is unprotected. It asks again when the guard changes or updates the list. The question itself grants nothing.
- **A new `gh` can start as soon as Nix has downloaded it.** The guard checks it without waiting for other packages. In this project's `nix develop`, the command waits up to five seconds for the kernel to know that copy. The guard hears only the name of the executable. An older guard, a timeout or a refusal leaves the usual protection in place. Other shells can still start a new `gh` before the guard knows it.
- **A list names programs without a version:** `openssh*:bin/ssh`, `libreoffice:*` for a whole package, `app:flathub.org.mozilla.firefox` for an app in a room that isn't from nixpkgs.
- **What an allowed program starts gets nothing.** The right belongs to the file that runs.
- **Foreign code takes the right away.** If something is loaded into an allowed program that doesn't come from a real folder in the store, as with `LD_PRELOAD`, it goes on as an ordinary program. The guard looks at such a folder at once, and one that is real doesn't count as foreign any more. What a program loads from its own protected files, such as Widevine in the profile of Firefox, doesn't either.
- **So does a debugger.** An allowed program that `strace` or `gdb` starts goes on as an ordinary one. Only root can attach a debugger to one that has its right already.
- **In a user namespace, a program can say that it is anything,** so there its file counts for nothing. A unit of an allowed program must not have an option of systemd that makes one, such as `PrivateUsers=`, `ProtectSystem=` or `PrivateTmp=` in a user unit. The password store comes with some, and `nix/modules/session.nix` takes them away.
- **Explorer and the profile service count as processes,** not as programs, because anybody can start a second Explorer on a screen of their own. They call `here`, and the guard checks that the session or systemd has started them. What they start gets nothing, but for copies of themselves.
- **Keeping versions follows no link out of your profile.** Every program can write there and in its `.git`. So what the profile service does there for commits, visits, undo and changes from other computers goes through the open folder (`crates/history/src/beneath.rs`), and a link is refused or replaced. `git` runs without the rights of the service. As the public half of the SSH key for your Git host, the service gives out only what is a public key.
- **A note has the program and all that have started it,** up to ten of them, as they were in that moment. Many programs have ended before anybody could look into `/proc`. The guard drains allowed operations separately and batches them in `files/audit.rs`. Only the owner's trusted readers can see these lines from `/var/lib/doma/guard/accesses.jsonl`.
- **A folder counts for as long as it is there.** The kernel knows a folder by its place in memory, and gives that to another one later. So a small program takes it off the list in the moment when it is gone.
- **A single file is written anew by many programs,** which then put the new one in the place of the old one. For the kernel, that is another file. Only an allowed program or Explorer can do that, and the guard protects the new one within milliseconds, by its name.

## Files that count by themselves

A file or folder in a protected one can have a list of its own, and only the innermost counts. Two things use that, and the kernel needs nothing new for them:

- **`picked`:** `doma-portal` says which files were picked, and for which process, before the app hears of them. For this file, the guard makes a list with the programs of the folder and this process, or `doma-room` if the app is in a room. It is gone when the process ends. The answer comes from a window of `doma-portal` itself, over a pair of sockets that nobody else can open, and that window opens only on the desktop of the session. Nobody else may call this. Explorer doesn't, because every program can have it open something (`org.freedesktop.FileManager1`).
- **`trashed`:** Explorer says what it has just moved to the Trash, and which thing that was from. The guard writes down where it really is, so that it holds after a restart, too. It is over only when its Trash is there and it isn't.
- **A file has one list in the kernel.** What two apps have picked belongs to both of them, and when one ends, the other one goes on. `told.rs` works out which list has a file, and gives it to the next one before the last one is forgotten.
- **The folders above** what is on a list have a number of their own, which nobody is allowed. So whoever may open one thing can't rename a folder that another one is in, too. If several lists have something in there, the strictest counts.
- **A file with a second name somewhere else** is protected by itself. After it was picked or in the Trash, the guard looks for its other name again.

## Apps in rooms

The home of Firefox in its room belongs to Firefox as a whole. Programs in a room can't be told by their files, so the room counts as one: `doma-room` tells the guard which app and program it starts, before it makes the room. If the program is a real one from the list, everything in this room may open what the app may.

- **A list means the package of the app,** not the file that runs. So `obsidian:*` is Obsidian, although it runs in `electron`. Here, Doma knows which app it is.
- **`doma-room` itself is protected** like an allowed program, and has to run with tools and settings of the system only. Otherwise somebody could start it with a tool of their own.
- **When Firefox starts a tab, the new process is still Firefox** while it waits for the room to check [what it wants to start](APP_ISOLATION_DESIGN.md#other-programs). The guard checks the installed copy of `doma-room` outside the room and registers its process number and start time. The kernel lets that process use `process_vm_readv` on its own descendants in the room during a filtered `execve` or `execveat`. It gives no right to write, debug or open files. The right ends when the outside process ends or changes programs. The guard checks it again after a restart.
- **Another program doesn't get into the room** while it may open something. `doma-room run --app firefox -- something-else` is refused with a sentence.
- **Your own protected folders** need two things: the app is on the list or you have picked the file, and its [own answers](APP_ISOLATION.md) allow it. `doma-room` opens the files for it, and a balloon names the app and not `doma-room`.
- **Flathub and downloads** count by their ID. That is weaker, because their files belong to you, and other programs can change them.
- **`doma-room` says what starts also while nothing is protected,** because it can be turned on while the app runs.
- **An app that was open before the guard knew of it,** as after the update that brings this, goes on. The guard looks for the rooms that are open when it starts, and reads which app each of them is from what `doma-room` was started with.
- **While nothing is protected, every app starts,** also if Nix doesn't answer and nobody can say whether it is the real one. Once the guard knows, an app that runs already keeps its files.
- **If its files are protected and Nix doesn't answer,** a new version of the app doesn't start, and a window says so: *Firefox can't start right now.* It works again when Nix does, and the box in Control Panel is the way out. If the kernel let it in without a proof, whoever holds up Nix could get into the profile of Firefox.
- **If the guard doesn't answer within 5 seconds,** `doma-room` tries to make a file in the home of the app. If that works, nothing is protected, and the app starts. If it is refused, the app doesn't start, and a window says: *Doma's protection isn't answering. Try again in a moment.* Otherwise Firefox would say that its profile is gone.

## The list and who may change it

`/var/lib/doma/guard/files.json` is the copy that counts. It has only what differs from `USUAL` in `crates/guard/src/files/list.rs`, so a new Doma can add to that. Everything that can change it is a `Step`, and `Rules::opens` says which ones open something. A folder in a protected one can be such a step, too, because only the inner list counts there.

- **A step from Control Panel or Explorer counts at once,** if the guard finds that it is the real one. For everybody else, it asks the owner.
- **`settle` brings the profile and this list together.** The guard keeps what the profile said the last time, and only what has changed in there since is a wish (`Rules::wishes_of`). So a profile that hasn't heard of a click yet takes nothing back. Steps that open nothing count at once. All others wait for one question, and `settle` itself never does, so nothing at the sign-in hangs on it.
- **What opens something counts as a wish only if the profile service saw it happen,** with **Get changes** or by hand. What it finds when it starts can come from a crash or from an older Doma. Then the list here goes back into the profile. Only a new installation asks about what it finds.
- **If nobody answers,** the profile stays as it is. The guard remembers what it said, and asks again at the next sign-in.
- **`include` is what the guard remembers for the profile service,** and only that one may call it: which protected files the owner has included with a click, and which files from the repository may still come. It is in `included.json` beside the list, because an older guard would write the list without it. `services/profile-service/src/held.rs` goes by it. If nobody answers, the usual six and what `protected-files.toml` adds are protected, and nothing goes in.
- **`allow` always asks,** whoever calls it. The window belongs to a user of its own, and takes only a real keyboard and mouse.
- **Every file of the guard is written anew, synced and renamed.** If the disk is full, a click counts until the next start, and the window says so. A `files.json` that can't be read is put aside, and the list comes from the profile. The log may fail, and nothing else ends with it.
- **Everything here can be called by a bad program,** as often as it likes. So nothing in it may panic, wait without a limit or grow without one, and a test tries that.

## What happens when

| When | Then |
| --- | --- |
| A folder isn't there yet | The guard waits for it to come, and protects it within milliseconds. What somebody has opened in there until then stays open to them |
| A folder is renamed or deleted | Only Explorer, root and allowed programs can. Explorer sends `Step::Move`. Otherwise the line stays and waits for the folder. An ordinary folder that comes after it isn't mistaken for it |
| Somebody renames a folder above it, such as `~/.config` | It is refused, also on a drive. Otherwise nobody would find the protected one at the next start. Only Explorer may rename one that a folder of yours is in, and sends `Step::Move` for that, too |
| Somebody has a link lead somewhere else, such as `~/.ssh` into `~/dotfiles` | Nothing stops that. `files.json` has all places where it has led, up to 20, and all of them stay protected until the owner takes the line off the list. The new one is protected as soon as the link is there |
| A drive with a protected folder is taken out | The line stays. When the drive is back, the folder is protected right after that, and may be open for a moment before. The same goes for what is in its Trash |
| Another program shows something in place of a protected folder, or it can't be opened | The kernel still protects the real one, and the line says what is wrong. If the guard starts anew meanwhile, the protection of the last one stays for the usual six |
| Firefox makes a new profile | It is protected from the first moment, because the folder with all profiles is |
| A folder is kept or no longer kept after restarts | The folder helper makes a copy in `/persistent/home`, where only root gets in, writes everything to the disk, and shows the copy in the place of the old folder. For the kernel, that is another folder. So the guard looks for the copy, too, and protects it within milliseconds, before it is shown. Should the disk be faster than the guard, the folder is open for the rest of these milliseconds. One that isn't kept any more stays as it is until the next start. What the folder helper clears away goes to the previous roots, which only root can open. `services/folder-helper/src/protected.rs` says what comes out of there only by a click. If the guard doesn't answer, that goes for the usual six |
| Many folders with code are new, as on a new computer or after an update | The guard tells the kernel about all of them first, which can take seconds when the disk is busy. It holds no folder of yours meanwhile, because **Keep after restart** would wait for that. A folder that comes or is kept in this time is protected right after it |
| A file has a second name elsewhere | The guard finds those when it starts and protects them, too. In a large folder that takes a while. Until then, the protection of the last guard stays, but after a start of the computer there is none |
| The guard hangs, crashes or is updated | Nothing changes. systemd holds the programs in the kernel meanwhile. The next guard reads in `/run/doma-guard/files.json` which rooms are open, what is allowed for a while and which processes have called `here`, makes sure that they are the same, tells the kernel all of it, and only then lets go of the old protection. If the kernel doesn't take one of the usual six, the old one stays. So Explorer goes on copying |
| The guard crashes again and again | The protection stays, and systemd tries again, more and more slowly, but never gives up. Otherwise a program could turn all of it off by making the guard crash. What is new isn't protected meanwhile. After the next start of the computer, everything is open |
| Root stops the guard | Everything is open again. This is also the way out if something is wrong: `sudo systemctl stop doma-guard-service`. With `mask --runtime --now` in place of `stop`, nothing starts it again before the computer does |
| The sign-in comes before the guard is ready | It waits for at most 5 seconds. What isn't proven by then is protected a little later |
| Nix doesn't answer | What was proven before counts. If that is nothing, nothing is protected yet, because the real programs would be refused as well. The guard asks again a few times, and the window says so. No answer is never written down as a no |
| A new kernel doesn't take the programs | Nothing is protected, and the window says so and why |
| A computer gets this with an update | The six usual things are protected from then on, and one balloon says so. Nobody can know who opened them before, so the list has to be right |
