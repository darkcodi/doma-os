# Security

Doma puts everything about your computer into Git, gets it back from there and gives coding agents a screen. This page says what could go wrong with each and what prevents it.

## Rules

1. **You have the last word.** It is your computer. Doma starts with safe settings and says what a choice means. Then it does what you decide.
2. **Reading a repository runs nothing.** Doma reads the profile in it and shows it to you. That is all.
3. **A profile comes from your own repository,** and from nowhere else. Doma has no way to open, try or take over the setup of somebody else.
4. **Your files stay yours.** Nothing from your home folder goes into the repository, unless you put it there.
5. **A profile is data.** Somebody else may have changed the repository, so Doma doesn't trust it. It checks the profile against the schema and applies it through its own modules. Nix code can only come from a Doma build. A profile can name a command for a shortcut to run, and the review shows it.
6. **What you reviewed is what gets activated.** Activation takes a snapshot ID, never a branch name.
7. **Agents have no access to your session** unless you grant it.
8. **An app from outside Doma asks before it gets what is yours.** [App isolation](APP_ISOLATION.md) says which apps do, and which don't.

## What each step can reach

| Step | What runs | What it can reach |
| --- | --- | --- |
| **Look** at what is in your repository, or **Check now** for a different update source | Nothing from that source. Doma reads the files for review | Nothing |
| **Use this source** | Doma saves the choice and builds the reviewed version | The same access as any [build](ARCHITECTURE.md#rust-builds). The new system waits for **Activate** |
| **Restore**, **Activate** | The setup, as your system | Everything |

That is the same for every Doma build: an official release, a fork or a folder on your disk.

## What could go wrong

The numbers refer to the [acceptance tests](TESTING.md#acceptance-tests).

| Threat | What stops it | Test |
| --- | --- | --- |
| Reading a repository runs code that somebody put there | Rule 2 | 5, 19 |
| A file gets into the repository by accident | No file is included until you say so. **Your changes** lists it before the commit | |
| A profile changes between the review and the click | Rule 6 | 7 |
| An import reads files outside the profile, such as SSH keys | Paths that leave the source root are refused before anything changes | 7 |
| Somebody changes your repository, and the profile opens a back door | The review puts [sensitive settings](#sensitive-settings) first | 19 |
| An agent reads or disturbs your session | Each agent has a separate compositor, home, clipboard and bus | 1 |
| An app reads your files, or sends something away | It runs in [a room of its own](#what-an-app-sees) and has to ask. What you allow, it can do. An app with **Allow everything** and one from before isolation have no room | |
| An app answers a question of Doma itself, covers it, or draws one | Only parts of the desktop can make that layer. The compositor draws it above everything, and gives it every key and click. The buttons wait until nobody types or clicks any more. An answer in a picture of a question allows nothing | |
| An app gets out through another one, with a link, a file or a program | Each pair of apps is a question, and what could start something is asked every time. A program from outside runs in the room of the app that started it | |
| Something that ran once starts again after each restart | [What nobody has declared is put away](#nothing-starts-by-itself) before anything of yours runs, and a balloon says so | |
| A shared window shows more than you meant | One window, read-only, never a sign-in prompt or the lock screen | 4 |
| A file or another computer writes something into [Terminal](DESIGN.md#terminal) that should run a command, read the clipboard or lead to a false address | Nothing that a program writes is taken for something typed, but the answers that terminals give. The clipboard is only ever written to. A link opens with `Ctrl` and a click, and shows its true address before | |
| A page puts something else on the clipboard than it shows, or a command that downloads a program and runs it | [Terminal asks](#a-paste-into-terminal) before a shell gets such a command, says where it loads from, and leaves out of every paste what nobody can see | |
| The lock screen crashes, or an update replaces it, and the session shows | The compositor keeps the session covered, and a new compositor starts locked | 21, 23 |
| Somebody finds the computer while [the picture](ARCHITECTURE.md#when-nobody-is-there) shows, after the time for the password, and gets in | The compositor locks by itself, without asking or waiting for another program. Every movement looks at the clock first. No program can take the picture away or put off the password | |
| The computer wakes up, and the session shows | It is locked before it sleeps, unless its owner has turned the password off. If that came too late, or if it slept without asking, the compositor locks as the first thing after waking up, and the time asleep counts like any other | |
| An app keeps the session from locking, by asking for that as a video does | Only until the owner locks it, and only while the app runs. `systemd-inhibit` and music don't count for that | |
| Letters of a password reach an app, because the lock screen isn't there yet, or because no password was needed yet | The compositor locks in the moment when the shortcut is pressed, and keeps what is typed after it for the lock screen. If a key ends the picture before a password is needed, no app gets what is typed in one go after it | |
| Someone steals the computer | The disk is [encrypted](INSTALLER.md#installing), unless you turned that off. A few names [can be read](#what-anybody-can-read) all the same | |
| Strangers can read your private repository | Doma checks before the first manual push and warns you. An automatic push waits if Doma cannot verify that the repository is private. Secrets in it are encrypted | 30 |
| You or an agent push a commit with a key in it, and strangers read it | [Doma looks at every push](#keys-in-a-push) and asks first. `git push --no-verify` goes around it | |
| A program that you have started reads your SSH keys, your cookies or the passwords of your apps | [Only the programs on a short list](#protected-files) can open those. The kernel refuses all others | |
| A program uses your key for GitHub, or reads a token, without you | [Doma Keys](#doma-keys) has them, and a window asks. `ssh`, Git and `gh` work without ever seeing one | |
| A key lies in a plain file, where every program can read it | [A daily look](#keys-that-lie-around) finds it. You can then move or protect it | |
| A program that you have started becomes root without your knowledge | [A window](#becoming-root) shows the command and asks. What you type yourself needs no answer | |
| An app opens your links or files from now on, without your knowledge | [A window](DESIGN.md#an-app-that-wants-to-open-your-files-and-links) asks first, and until then the app from before opens them. Doma knows which app would take over, but not always which program wrote that. So it also asks about an `xdg-settings` that you typed yourself. A program outside a room can still change files in your home folder, such as your profile | |
| A project from the internet starts something as soon as you go there, or start a tool in it | [Doma shows it first](#projects-of-somebody-else) and holds it until you answer, as far as it can | |
| A package that you use turns out to be bad, or has a hole | [Versions younger than 7 days wait](#no-package-younger-than-7-days), [a daily look](#known-holes-in-packages) finds known holes, and [`doma hit`](#was-i-hit) says whether you had a bad one | |
| Somebody else with access to your repository wants your secrets | Only the recovery key opens them for a new installation, and it isn't in the repository | 20, 30 |

Names can be private too. A list of apps or a folder called `~/Projects/secret-client` says something about you, and they are in the repository as they are. That is one more reason why it has to be private.

**What you allow an app is in there, too:** the names of folders and files, internet addresses and devices at home that you have answered about, also those with a no. If you take an answer away, earlier versions still have it. The names of the versions have only the names of the apps.

### What anybody can read

A computer has to start before anybody can type the passphrase. So one small partition of the disk isn't encrypted: `/boot`, with the kernel and with what the [menu before the start](DESIGN.md#before-the-start) shows. Whoever has the computer in their hands can read it, without the passphrase and without you.

- **The names of your versions are there,** as in [History](DESIGN.md#history): what you wrote when you committed, such as *Add Blender*, with the day and the time. That goes for every version that the menu can start, up to 100, and also for one that only changed a wallpaper. The owner decided it on 27 December 2026. If a name says more than others should know, choose other words when you commit.
- **The computer's name is there, too,** because NixOS writes it into the name of every system. The menu doesn't use it.
- **Nothing else that is yours.** The menu gets a number, a time and a name for each version, which system belongs to it, where a start without a choice leads, and how large it has to draw. The partition also has the number of the version that was started last. Your name, your files, your repository and your list of apps are on the encrypted part, and so are the IDs of your commits.

The names come from a repository that others may have written to. So they are cleaned and shortened twice, before they are written there and before they are drawn. They are only ever drawn. Which systems there are, the menu knows from systemd-boot's own files.

**Whoever changes that list can't choose for you.** A choice leaves only a number behind, in the memory of the firmware. Doma looks it up on the encrypted part, and it only counts there if the version with that number has the very system that has started.

## Sensitive settings

A profile without a line of code can still do harm. When it comes back from your repository, the review lists these first: ([Proposed](DECISIONS.md#filled-in-by-these-docs))

- A Doma build that isn't an official release, or that Doma couldn't check, because its code runs with full rights
- Versions of apps that Doma couldn't check, because a commit of a fork can look like one of NixOS
- Trusting another package cache or signing key, or changing which Debian repositories Software can use
- Allowing incoming connections over Tailscale, or opening a network port
- Changing Mail accounts or which senders may load pictures automatically
- Changing the build server, the access a project has, or the tools used to compile and link it
- Taking [younger packages](#no-package-younger-than-7-days) than before
- Running a command from a shortcut or at sign-in
- Getting [an app from an address](PROFILES.md#what-you-see), or another file for it than before
- Changing DNS, proxies or trusted certificates
- Adding users or changing their rights
- Letting programs become root [without a question](#becoming-root)
- Turning off [Doma Keys](DOMA_KEYS.md), or leaving it open while the screen is locked
- Locking later when nobody is there, or never
- No longer asking before a project of somebody else starts something
- Choosing another app for any kind of link or file, or taking such a choice away, because that app gets whatever you open, and no longer [asking before an app takes them over](PROFILES.md#security)
- Letting [new things start by themselves](#nothing-starts-by-itself) again
- Doing nothing when the lid is closed, plugged in or on battery, because a laptop that stays on in a bag gets hot. Every other choice for the lid is safe
- No longer asking before a [push with a key in it](#keys-in-a-push)
- Allowing an app more than it may do on this computer now, in **Get changes**. A program from outside Doma needs your yes for that, and Doma never does it by itself. **A whole setup that comes to a new computer brings its [answers](PROFILES.md#what-each-app-may-do) without a word in the review.** Whoever can write to your repository could have changed them. Control Panel, **App Permissions**, shows what counts

A build isn't official because it is called `1.0`: GitHub also hands out the commits of forks under the address of the original. Once you have opened a profile, Doma therefore asks GitHub and NixOS which versions they released. It doesn't say who asks. You can go on before the answer is there.

**Doma Update asks the Git host** for its releases, branches and newest commits, without an account and without saying who asks. For **Folder**, the commit comparison uses the local checkout.

## No passwords after sign-in

You type your password to sign in and to unlock the screen. After that, Doma doesn't ask for it again: not when you go back in History, and not for installing, updating or `sudo` either. There is one person per computer, and the computer is theirs. ([Proposed](DECISIONS.md#filled-in-by-these-docs) for everything but History)

Doma's own apps still wait for your click before they change the system. If another program asks Doma for a change, a prompt says which program it is and what it wants. For a change of the profile, it comes only if that brings one of the [sensitive settings](#sensitive-settings). That keeps you informed. A program that wants to be root itself has to wait for [another window](#becoming-root).

**The catch:** a harmful program that runs as you can still read and change your files. A password prompt wouldn't protect those either, and on a computer with one person they matter most. That is why apps from outside Doma run [in rooms](#what-an-app-sees), where there is no `sudo` and nothing of yours. The catch stays for what you start in Terminal, and for apps that may do everything.

### Becoming root

Before version 0.3.0, every program that ran as you could become root without a question. Now a program needs your click, and what you type yourself still needs nothing. ([Decided](DECISIONS.md#the-product))

| Who wants root | What happens |
| --- | --- |
| **You type it** in Terminal, in another terminal app, on a console or from another computer over SSH | It runs at once |
| **You click** in one of Doma's own windows | It runs at once |
| **A program or a script,** also one that you have started yourself | [A window](DESIGN.md#a-program-that-wants-root) shows the exact command, its folder and what started it. **Allow** counts once, or for everything this program starts, for 15 minutes |

- **The guard** decides this, a service that runs as root (`services/guard`). `sudo` loads a small part of Doma that asks it for every command, whatever stands in the environment and whenever somebody was asked the last time. polkit asks it, too, so `systemctl`, `pkexec` and `run0` go the same way. What polkit allows everybody at the computer stays free, such as mounting a USB drive, and so do the settings of networks.
- **Typed** means that only shells are between the command and a terminal that the session has started, and that the command has the keyboard. The kernel says who has started whom, and a program can't change that. If a part of the chain is gone, it isn't typed. Neither is what a program types: `tmux`, `script`, `expect`, a terminal inside of an editor, or `ssh` to this same computer.
- **Your shell has to be as you left it.** A bad program can write `sudo` into `~/.bashrc`, or a function with the name of `ls` that runs it, and that would look typed in every new tab. So the guard also looks at what your shell has read, and at programs in your `PATH` that take the place of one of the system. If something has changed since you signed in, the window comes and says so: *~/.bashrc has changed since you signed in.* **Was it you?** Choose **From now on, because I have changed it myself** once, and nobody asks about it again, also not [after the next restart](#nothing-starts-by-itself).
- **Only the window can answer.** The guard starts it itself, as a user of its own (`doma-question`), so no program of yours can look into it, change it or end it. It lies above everything, and only a real keyboard and a real mouse work in it, not one that a program has made with `/dev/uinput`. Before the guard shows it, it makes sure that the desktop behind the socket is the one that the sign-in has started. In the first moment, nothing in it can be clicked, and somebody who is typing gets more time.
- **A terminal that a program opens isn't yours.** Nothing in it counts as typed. Otherwise a line in `~/.bashrc` could become root whenever a program likes.
- **Nobody else clicks and types for you.** Every window of Doma that the session or one of its services has started makes sure that it is on the desktop of your sign-in, and otherwise doesn't open. One that a program starts by itself, on a screen of its own, can say nothing in your name. Search can choose a command in a window, such as **Activate**, because you have chosen it there. The compositor takes that only from the Search that the sign-in has started. The same goes for keyboards made for input methods, and the kernel doesn't let a program type into its own terminal.
- **A part of Doma has to be one from the start.** A program could connect to the message bus, leave the connection to a helper and then turn into Control Panel. So the sign-in marks everything else that it starts, and no program gets rid of that mark. A service of Doma that systemd has started proves to the guard which connection is its own. If another program has started it, it takes a little of a limit away from itself before it does anything else. Nobody can give that back, so it never counts as a service, also once that program has ended.
- **15 minutes** end early when the program ends, and Event Viewer can [take them back](DESIGN.md#event-viewer). A second Claude Code in another tab has to ask for itself. What **Cargo, npm, pip or `make`** start isn't covered: it always asks in its own name, because you meant Claude Code, and not each crate that it builds.
- **The name in the window** is Claude Code only for a file where Claude Code usually is, or one that you have started yourself. For any other, it is *A program named claude*, with its folder.
- **Nobody there?** After 5 minutes the answer is no. A refused program reads on its error output that it was refused and shouldn't try again. After three no in a row, Doma doesn't ask about that program for a minute, then two, then four. If nobody was there, the pause is never longer than 8 minutes.
- **Everything gets into a list,** also what you type: **As root** in Event Viewer. It is in `/var/lib/doma/guard`, only root can read it there, and it keeps half a year or 4 MB. What Doma's own services do for you as root, such as activating a version or restarting a service, is in the log **Doma** instead.
- **If the guard is missing or stuck,** what you type still works, whatever has changed, and a program gets a no. If its part in `sudo` can't be loaded, `sudo` doesn't start at all. Then choose an earlier version [before the start](ARCHITECTURE.md#from-the-menu-before-the-start).
- **Turn it off** in Control Panel, in [Security Settings](DESIGN.md#security-settings), or with [`security.ask-for-root`](PROFILES.md#security) in the profile. On the [live system](INSTALLER.md#starting-from-the-drive), it is off.

**What counts as changed,** from the source to the smallest doubt:

- **It isn't the version that is allowed.** Root keeps that list for [Starts by Itself](#nothing-starts-by-itself), and compares the files only when you type something that needs root. That takes a few thousandths of a second, and nothing runs in between.
- **It has changed since your shell started, even if it is as before now.** A line can put the old text back after it has done its work. The time that counts is the one that the kernel notes for each change. `touch` can't set it. So an older tab asks, too: `source ~/.bashrc` leaves no trace, and nobody can tell afterwards which version a shell has read. A new tab is fine again as soon as the file is.
- **It has gone,** such as a `~/.bash_profile` that was there only for a moment. The kernel tells the guard about each one.
- **A variable was there before your shell,** such as `LD_PRELOAD` or `PROMPT_COMMAND`, and your session doesn't have it.

**Without a screen,** such as over SSH, nobody can click. Then rename the file that has changed and sign in again. If Doma has no list, because [`nothing-by-itself`](PROFILES.md#security) is off or the list is broken, whatever is older than the start of the computer counts as yours. If it can't look at all, it asks.

The same goes for every other place where a typed command needs no question: `systemctl` and `run0`, `doma` when it switches systems, `doma-starts allow`, and Doma Keys.

**The other doors to root:**

| Door | What stops a program there |
| --- | --- |
| The helper that switches systems, because whoever chooses the system is root | It obeys only Doma's profile service, a command of Doma that you have typed, and root. Everybody else has to wait for the same window. The profile service [asks you](#no-passwords-after-sign-in) for programs from outside |
| Starting and stopping services | The profile service alone may ask for it, and nobody but root can stop the guard |
| The helper for kept folders | Nothing more than before. It only moves folders inside of your home, and [treats each request as hostile](#programs-with-full-rights). What is [protected](PROTECTED_FILES.md#what-is-protected) comes out of an earlier start only by your click in Explorer |
| `su`, `sg`, `newgrp` | Root has no password and can't be signed in to. Groups have none either |
| `passwd`, `mount`, `umount`, `fusermount3` and the two for user namespaces | They get root from their file and do one job. Yours can't mount what `/etc/fstab` doesn't offer |
| Groups | You are in `wheel` and `networkmanager`, and not in those of disks, containers or virtual machines. **If you add Docker to your profile and yourself to its group,** every program can become root through it |
| Nix | Only root is trusted. A build runs as another user |
| Drives | A program can mount a USB drive, but nothing on it can become root |
| Files of yours that root reads | The greeter reads one with your name and your wallpaper, as a user without rights. Nothing of root runs a file of yours by itself |

**What stays open:**

- **A program that you type yourself can turn into `sudo`** without a trace (`exec`). Then it looks as if you had typed that. What it starts is seen, and so is everything below Claude Code or Cargo.
- **What your shell reads from somewhere else.** Doma knows [the files that a shell reads by itself](#nothing-starts-by-itself), the scripts that these name, and which `.envrc` direnv may run. It doesn't know what `nix develop` runs in a project, files that a script reads in turn under a name that it puts together, and settings of other terminals. An app of your profile that has the name of a program of the system comes first, too.
- **What was there before.** A line that was in `~/.bashrc` when Doma looked for the first time counts as yours.
- **Tools that make a keyboard of their own** (`/dev/uinput`) can type in Terminal. Only root may do that at first, but some apps for controllers and macros change it.
- **Allowed is allowed.** The window shows the command, and not what is in a script that it starts.
- **A yes for 15 minutes is also one for whoever can tell that program what to do.** [More about that below](#a-yes-for-everything-it-starts).
- **The session and the compositor run as you.** Linux doesn't let one of your programs change another one that it hasn't started. Somebody who writes an attack for Doma itself could still find a way, for example by replacing the whole desktop.

#### A yes for everything it starts

It is there for root for 15 minutes, for [a key](DOMA_KEYS.md) for 4 hours, and for [protected files](PROTECTED_FILES.md) for 4 hours. The kernel says which program has started which. It doesn't say who has written the line that a shell reads. **So such a yes is one for every program of yours outside of a room, if somebody writes an attack for it.** We tried that for root on 31 December 2026, with the real guard, real shells and a stand-in for the window and for `sudo`. A program named `claude` had the yes, and another program had heard a no:

| The other program | What came of it |
| --- | --- |
| Asks by itself | A window, and the no counts |
| Writes its line into the pipe from which a shell of `claude` reads its commands | The guard says yes at once, and the list says that `claude` was it |
| Writes its line into a file that each new shell of `claude` reads first | The same |

- **An agent gives its shells no such pipe if it uses a socket,** which nobody else can open. The Claude Code of this day does. But its scripts have pipes among each other, with `… | sh` or `<<EOF`, and every shell reads files that all of your programs can write.
- **We found no honest rule against it.** Whoever has written into a pipe can be gone before the shell reads it, so looking for a stranger there finds nobody. A new question for every shell with a pipe would come for ordinary scripts, and the way over a file stays. An agent also writes a script and then runs it all the time, and nobody can tell afterwards which program has changed it.
- **What covers less:** **Once** is for the one command in the window. **Take back** ends a yes early, and so does the end of the program. What Cargo, npm, pip or `make` start is never covered. An app [in a room](#what-an-app-sees) can't see your other programs, and writes only the files that you allow it.
- **[Always](DOMA_KEYS.md#always) is there only for a key,** and only for a program that is proven to be the real one from nixpkgs. It has the same gap, and it never ends by itself. That is its price, and the window says so: every program of yours can start that one, and so use the key.

### Nothing starts by itself

A bad program that ran once would like to run again tomorrow. For that it leaves something behind that starts without you: a service in your home folder, a line in `~/.bashrc`, a hook in the settings of an agent. **After a restart, only what your system declares or you have allowed starts from your home folder.** The system itself is made anew at each start anyway. What a project starts while you work in it is [another matter](#projects-of-somebody-else).

**At the start of the computer, before anything of yours runs,** `doma-starts` looks at the places from which something starts:

| What | Where, for example |
| --- | --- |
| Services, timers and the environment of all programs | `~/.config/systemd/user`, `~/.config/environment.d`, `~/.local/share/dbus-1`, the settings of the sound service |
| What a shell reads | `~/.bashrc`, `~/.profile`, `~/.zshenv`, `~/.config/fish`, what completes your commands, tmux, direnv |
| Programs and menu entries in place of one of the system | `~/.local/bin/git`, `~/.cargo/bin/cargo`, what `nix profile` has installed, a `firefox.desktop` in `~/.local/share/applications` |
| Settings that start a program | Hooks, servers and plugins of Claude Code, Codex, Gemini and Cursor, `core.hooksPath`, `core.fsmonitor` and aliases with `!` in Git, `ProxyCommand` in SSH, `rustc-wrapper` and others in Cargo, npm, Nix, GnuPG, and the start files of Vim, Neovim and Emacs |
| Scripts that one of these names | `~/.claude/hooks/done.sh` |

- **New ones are put away,** into `~/.local/state/doma/put-away`. Nothing is ever erased.
- **Changed ones go back to the version that was allowed last,** so your aliases are there also on the morning after somebody has touched `~/.bashrc`. The changed one is put away.
- **Of files that change all the time, such as `~/.claude.json`, only the setting goes.** The rest stays.
- **[A balloon](DESIGN.md#starts-by-itself) says so after you sign in,** with **Show it** and **Allow**. What you allow comes back and stays, until it changes.

**The first start after the update puts nothing away.** Whatever is there then counts as allowed, once. The same goes for a new computer, and for one where this was turned off for a while.

**You change `~/.bashrc` yourself every week?** Then the balloon comes after the next restart, with one click. For what Doma writes for you there is none: files from your repository, and earlier versions that you bring back.

**Who can say Allow?** Only a click in the balloon or in Control Panel, or you in a terminal with `doma-starts allow nix-update.service`. If another program says it, a window asks you. The list of what may start belongs to root, and the words beside the button come from there, too.

**Nobody is locked out.** Nothing waits for this for more than 25 seconds. If it fails, the computer starts as it did before, and Control Panel says that nobody has looked. `doma-starts list` shows everything in a terminal, and the files are in your home folder. `nothing-by-itself = false` under `[security]` in your profile turns it off. That needs an activation, so no program can do it by changing a file.

**What it doesn't stop:**

- **What a bad program does right now.** It can steal in the minute in which it runs. This only keeps it from coming back.
- **Your profile.** What it starts at sign-in or with a shortcut counts as declared, and so do its apps. A program that changes your profile shows up under **Your changes**, but no balloon says so.
- **What is in your projects:** their hooks, `build.rs`, `.envrc` and direnv's list of allowed ones. For those of somebody else, [Doma asks when they come](#projects-of-somebody-else). An `.envrc` that direnv may run since today makes your next `sudo` [ask](#becoming-root).
- **Programs that you start by their own name,** such as `~/.cargo/bin/shop`, and the files of a program that isn't a script. They change with every update.
- **A changed plugin** of an agent or an editor. What turns it on is looked at, and what it consists of isn't.
- **`~/.ssh/authorized_keys`.** It starts nothing, and whoever works from another computer would be locked out.
- **A program that has become root.** It can write the list.

`services/starts/src/places.rs` has the whole list of places, and what isn't in it and why.

### Who may install an app

Most apps [need no root and no **Activate**](ARCHITECTURE.md#the-app-layer). So the question comes before anything is downloaded: ([Proposed](DECISIONS.md#filled-in-by-these-docs))

- **In Doma's own windows,** your click is the answer.
- **Another program that asks Doma** has to wait for the prompt, such as a script with `doma profile add`. So does that command if you type it yourself. The prompt names the program and the app. The same goes for removing an app, for taking a change back and for **Get changes**, if apps would come or go with it.
- **Whoever edits the profile by hand isn't asked.** A program that runs as you can do that, too.

**The link to your apps belongs to you.** A program that runs as you can let it lead somewhere else, and then your session finds other programs under the names of your apps. `sudo` does as well, if you type only a name. The window about [root](#becoming-root) shows the whole path of such a program. Nothing that starts as root by itself looks for programs there. The activation helper never opens a path that somebody names. It only compares it with those that it knows.

**An app can't become a part of the system on its own.** Rules for polkit and services for the message bus of the system only count from the system's own folder, and only a switch changes that. An app that has some is [built into the system](ARCHITECTURE.md#apps-that-need-a-part-of-the-system), and you activate it.

**An app can't answer for Doma.** Whatever it brings for a name that belongs to Doma on the message bus of your session, such as the prompt or notifications, is left out of the set.

**Apps from nixpkgs only come from package caches that sign what they have.** A fork can have some for [Doma's finished programs](#finished-programs) that nobody signs, and there is no list of hashes for apps. So Nix doesn't ask those when it gets apps.

**[Flathub](APP_ISOLATION.md#from-flathub) signs what it has, too,** and Doma checks that with the key in its own source (`crates/updates/data/flathub.gpg`). The signature says that a file is from Flathub, and not that the app is harmless.

**Nobody signs [a file that you have downloaded](APP_ISOLATION.md#from-a-file).** So nothing of it runs before it is in its room or in a VM, and its install scripts never do. It is unpacked in a process of its own, by the same rules as [an archive](#archives), but not yet within its limits: a mistake in what reads it would have the rights of your session. What it says about itself is cut to one short line, and each question says that it is a download.

### A new password

[Users and Passwords](DESIGN.md#users-and-passwords) in Control Panel changes it, and so does `passwd` in Terminal. The field for the old one is a courtesy and no wall: whoever sits at your unlocked computer can set a new one with `sudo passwd`.

1. **The old one is checked first,** by the same small program that the lock screen uses. If it is wrong, nothing has changed.
2. **The new one is typed twice.** An empty one isn't possible. The first time, it can be pasted. The second time it has to be typed, because nothing can be pasted at the sign-in: a letter that your keyboard doesn't have would lock you out.
3. **`passwd` swaps the two in one step.** PAM writes the new list of accounts beside the old one and puts it in its place, so one of the two always counts. In the same step, the place where apps keep their passwords gets the new one. `passwd` says nothing if that fails, so Doma looks at the end whether its files have been written anew, and says so if they haven't.
4. **Doma tries the new one.** What `passwd` says isn't believed alone. If the new one doesn't sign you in, the old one is put back.
5. **Doma waits until the disk has it.** The clean root forgets passwords, so a service stores the hash in persistent storage, where only root can read it. If the power fails before that, the old one works after the restart, and apps may then want the new one for what they have saved. So the dialog says to remember both until it is done.

**Where the password goes:** from the dialog through one pipe to `doma-check-password` and through another to `passwd`. It is never in a command line, in the environment, on the bus, in the profile or in what Control Panel remembers. No log has what somebody types in Doma, even if `DOMA_LOG` asks for everything. The memory it was in is wiped once it isn't needed any more. From the first letter until the dialog closes, no other program of yours can look into the memory of Control Panel. A crash leaves no copy of it on the disk, afterwards neither. `passwd` gets an answer only to a question for the old or the new password. If it asks for anything else, it gets none, and the old one stays. No program of Doma has new rights for this: `passwd` is the one of NixOS.

### Root and other computers in Terminal

A tab of Terminal in which root runs something [is red](DESIGN.md#terminal), and one on another computer has its name. That is against mistakes, such as a command in the wrong tab, and not against attackers.

- **The kernel says it, and not the program.** Terminal asks which programs have the keyboard in the tab, and who runs them. Titles and prompts count for nothing, because every program can write those.
- **Root is root of this computer.** That is so for `sudo`, `su`, `doas`, `pkexec` and `run0`, once they have started something, and not while they wait for a password. `sudo -u postgres` isn't root, and neither is root in a container without rights or in a namespace of its own.
- **Another computer is one that gets what you type.** Git, `scp`, `rsync` and a tunnel also use `ssh`, and have no mark. The name is what stands in the command, so with an address or a name from `~/.ssh/config` that is what you see.
- **What can't be known has no mark.** What runs inside of `tmux` or `screen` belongs to their server, and Terminal sees only the window to it. Nobody here knows who you are on the other computer, or whether you go on from there to a third one. `machinectl shell` isn't recognized.
- **The mark can be a moment late.** Terminal looks a quarter of a second after something was written, when the program that it saw has ended, and when the window gets the keyboard. While `sudo` waits for a password, it looks a few more times within a minute. A script that waits without a word and then starts `sudo` without a word can be missed until the next line. At rest, nothing looks.

**View > Settings** in Terminal turns the marks off.

## Programs with full rights

Seven programs run as root: one switches to an approved system, one mounts kept folders, one handles sign-in, one remembers which radios are off, one says what a slow start waits for, one puts away [what would start by itself](#nothing-starts-by-itself), and the guard decides [who else becomes root](#becoming-root). [Architecture](ARCHITECTURE.md#the-pieces) describes them. Each does one job, has no interface of its own and treats every request as untrusted. The first one works out for itself which system belongs to the snapshot you approved. The one for the radios takes no requests at all, and can write to nothing but its own folder and their switches. The one that puts things away opens nothing in your home folder. A process with your rights does that for it, and is ended if it takes too long. The guard listens to root and to the vault of Doma Keys, answers polkit, and lets you read its list and take a permission back. It also gives the kernel the list of your [protected files](#protected-files). Beside these, PAM starts a small one for a moment, which hands the password of a sign-in to [Doma Keys](#doma-keys). Doma Keys itself doesn't run as root. It has a user of its own.

The first one also **starts, stops and restarts a service** for [Services](DESIGN.md#services). It takes one name, which has to be that of a service that systemd has, and one of three words. A path, two names, an option or another kind of unit is refused before systemd hears of it. It never starts what opens a shell of root, turns the computer off or erases something, and none that is made from a template of the system, because what stands after the `@` would go to a program that runs as root, such as the name of a kernel module. Only the profile service may ask for this: the helper looks at which program is behind a request, and takes nobody else but root. The profile service asks you first if a program from outside Doma wants it, with the name of both. `sudo systemctl stop` leads to [the other window](#becoming-root).

The app proxy runs as you. It passes on everything that third-party apps show and receive, so it talks to nothing but those apps and the compositor.

Nothing of [app isolation](APP_ISOLATION_DESIGN.md) runs as root. The program that holds a room runs as you, outside of the room, and reads what the app sends: file requests, packets, commands and messages. So it treats all of that as hostile.

## Secrets

Some files and passwords should be there again after a new installation and are nobody else's business. [Include them encrypted](PROFILES.md#files-in-your-repository). They are then in your private repository, and nobody else can read them. Programs that you start can: the key of this computer lies in `~/.local/state/doma`, where all of them can read it. So a [protected file](PROTECTED_FILES.md#in-your-repository) is included only after your click.

**Each installation makes a key of its own,** so a new one can't read your secrets at first. Your **recovery key** opens them: 24 words that you make in Control Panel, under **Users and Passwords**, and type in once, in the installer or later. The new key protects future copies. An old key may still open earlier versions. Each setup has its own `secrets/keys.toml` and recovery words. Everybody with access to the repository can read every unencrypted file, including earlier versions, on every computer. Store the words away from your computer.

**Copy to clipboard** copies all 24 words in order, separated by spaces. Switch to your password manager and paste them there. **The clipboard forgets them after a minute,** as with every value that you copy in [Doma Keys](DOMA_KEYS.md). They go sooner when you leave the words, cancel, close the window or lock the session. A newer copy stays. What you paste them into keeps them. To check what you saved, copy the words back from your password manager and paste them once in the next step.

**Users and Passwords** shows that your recovery key is set up, even before you include a file. The **Public key ID** is the first twelve digits of the fingerprint of the public key this computer trusts. You can use it to tell keys apart. It can't open your files or tell you whether you wrote down the right words.

**Replace Recovery Key…** shows that ID again and warns you before making new words. **Cancel** is selected. Nothing changes until you choose **Save** after typing the new words back. Doma saves the new public key first. It then uses the new key to re-encrypt the current passwords and files this computer can open. If that stops partway through, the new key may already be in place. Keep the old 24 words too. Earlier versions in your repository still use the key they had at the time.

**Once the 24 words open [Doma Keys](DOMA_KEYS.md#the-24-words), too,** that button leads there, so that one paper goes on opening both. Those words open every password that you have. So keep them on paper: in a password manager on your phone, whoever gets into that one gets into everything here.

If a computer was lost or stolen, change the passwords as well, because it could already read them.

**Everybody with access to the repository can also write into `secrets/keys.toml`.** It is public, and a line in it counts only if a computer that you trust, or your recovery key, has signed it. They can still damage the file or fill it with junk:

- **Get changes** leaves out a list that is damaged or far too long, and says so. Your computer keeps its own. Commit and push to put that one there again. If the file is gone or shorter, bring back an earlier version. It opens everything again.
- If they have called one of your computers removed, **Your changes** asks you about it again, because the list doesn't say who removed it.
- They can write false questions to be let in. **Your changes** and Doma Keys show eight at a time: first those about computers that you know, then the others in an order that nobody else can work out. A lot of them can still hide a new computer. Your recovery key lets it in without a question.
- If you type your recovery key on a new computer while the list in the repository is damaged, it opens nothing there until an earlier version is back.

**Some things are better left out of the repository:**

- **Sign-ins**, such as those of a browser. They change all the time and belong to one computer. They survive restarts there, and never leave it. On a new computer you sign in again.
- **SSH keys**, if a new installation can have a new one. When a laptop is stolen, you then block only its key. Doma does this for your Git host. You can still include a key, encrypted, and have it again.
- **Services you sign in to**, such as Tailscale. The profile installs and sets it up, and you sign in again after a new installation. Tailscale has keys that could do this for you, but they [expire after 90 days at most](https://tailscale.com/kb/1085/auth-keys). One from your repository would usually be too old when you need it.

**How it works.** Everything is encrypted with [age](https://age-encryption.org/). Passwords for services are decrypted by [agenix](https://github.com/ryantm/agenix) when a system is activated. The `agenix` command itself isn't used, because it reads its list of keys from a Nix file. Encrypted files from your home folder are decrypted by Doma, and only you can read them there. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

agenix comes with [two warnings](https://ryantm.github.io/agenix/threat-model-warnings/) that Doma has to pass on:

- **Only store secrets you can change.** Whoever copies an encrypted file today can keep it and try again in the future.
- **An encrypted file isn't signed.** Someone who can write to your repository can replace one without knowing the old value. The diff therefore names every secret that changed.

## Doma Keys

[Doma Keys](DOMA_KEYS.md) keeps logins, passkeys, SSH keys, tokens, the values of projects and the passwords of apps. What it is for, and what every window means, is on its own page. This is what it holds against:

| Who | What stops them |
| --- | --- |
| A bad `build.rs`, an npm package or a confused agent | Nothing of it lies in your home folder. Every use needs a click of yours, for exactly this server or this command. `git push`, `ssh`, signing and `gh` never see the key. A log says who used what |
| A program that pretends to be the window, Firefox or the lock screen | The [guard](#becoming-root) looks at the running file and at who has started it. Each message has to come from the process that was looked at |
| A website | The list opens after a click of yours in a field, only with logins for this very address. Nothing is filled in by itself, and a frame of another site gets nothing |
| Whoever can read or write your repository | Every entry is encrypted, and only a computer that you have let in can sign one. They can hold an update back and see how many entries there are and how large |
| Whoever steals the computer | The disk is encrypted, and so is the vault, with your password. A guess costs about half a second and 64 MB |
| Somebody at your unlocked desktop | Nothing. They can click **Show**, as you can |

**What it doesn't stop:**

- **What a program does with a value that you gave it.** `cargo publish` and `doma keys run` hand the value over. Then it is in the environment or in a pipe, and your other programs can read those.
- **A yes for 4 hours.** Everything that this program starts is covered until then. **Allowed now** takes it back.
- **A yes for always.** Every program of yours can start the one that has it, and so use the key at that server, but never read it. [More](DOMA_KEYS.md#always).
- **Root.** It can open everything, so [the window before that](#becoming-root) matters most.
- **A lost paper.** Whoever has the 24 words and your repository has everything.

**If it is broken, nobody is locked out.** The sign-in waits for it no longer than 3 seconds, and goes on without it. Tests have shown that, and [no real computer yet](STATUS.md#twelve-pieces-of-security).

## Protected files

Every program of yours could read your SSH keys. Now the kernel lets only a few programs open them, and the same goes for the token of `gh`, the profiles of Firefox, 1Password, Telegram, the passwords of your apps and the folders that you add. [Protected files](PROTECTED_FILES.md) says what that means for you and how it works.

| What it stops | What stops it |
| --- | --- |
| A build script, an extension or an agent that reads your keys or your cookies, also over a link, another mount, a room of its own or io_uring | Small programs in the kernel (BPF LSM), which look at each opening, and at each new name, link and deletion |
| A program with the name of a real one, or one that shows itself in its place | The file on the disk counts, and only if Nix has it from a cache that root trusts, or root has installed it |
| Code that somebody loads into a real one, or a debugger | It goes on as an ordinary program and opens nothing |
| A guard that somebody makes crash | systemd holds the protection, and starts the guard again for as long as it takes |
| Somebody who moves a key to where nobody looks for it at the next start: with another link, with a new name for a folder above it, or by waiting for the Trash | The folders above keep their names, and the guard remembers all places where a link has led and what is in the Trash |
| A program that writes an extension, a proxy or a search engine into [`firefox.toml`](PROFILES.md#what-you-have-chosen-in-firefox), so that Firefox takes it | Doma asks you first and shows each of them. Only the profile service writes into Firefox, and a program without any rights reads its files |
| A program that hides its refusal behind a harmless one | The guard marks each refusal that is worth a balloon, and the balloon is about all of them |
| A program that has Doma copy a protected file, or write one, with a line in your profile | The profile service asks the guard what is protected and what you have [included with a click](PROTECTED_FILES.md#in-your-repository). Both are with root |
| A click by a program on **Allow** | [The window for root](#becoming-root) and this one are the same: a user of its own, and only a real mouse and keyboard |

**It stops programs that collect files, and not one that was written against exactly this.** Whoever may start `ssh` can sign in with your key, and can start it with settings that hand the key to somebody else. `gh auth token` prints the token. So SSH keys are only safe from such a program in Doma Keys. What is open after a start of the computer until the guard is ready, for a visit to an older Doma, or on a drive that another program shows, is open to it as well. The whole list is [there](PROTECTED_FILES.md#what-it-doesnt-stop).

**Nobody is locked out by it.** Root may always. `sudo systemctl stop doma-guard-service` opens everything, and so does a kernel that doesn't take the programs, or a Nix that can't say which programs are real. The window says so then. An isolated app starts whenever its files are open.

## Keys that lie around

Many programs keep their keys in plain files, and every program you start can read those. Once a day, Doma looks for such keys, and the window [Keys in your files](DESIGN.md#keys-in-your-files) shows them. For each, you choose: move it into Doma Keys, or protect the file.

**Where it looks.** First where programs are known to keep their keys, such as `~/.cargo/credentials.toml`, `~/.aws/credentials` and the history of a shell. Then `.env` files and other small texts in your home folder. The list of places is in `crates/loose-keys/src/places.rs`.

**Where it doesn't look:**

- **What Git has.** [A key in a push](#keys-in-a-push) is found there. Only a `.env` that Git has counts here, too.
- **Browsers, password managers and apps in rooms,** which guard what is theirs.
- **What is [protected](#protected-files).** Not every program can read that.
- **What agents have written down about their work,** in `~/.claude` and `~/.codex`. It changes all the time, and nothing in it could move. Their sign-in in there does count.
- **Caches, folders with what builds made, other people's packages, and files over 256 KB.**
- **Links, other computers and phones.** A drive that isn't there can't hold it up.
- **Keys with a passphrase.** The file alone opens nothing.

**It keeps no key.** The list in `~/.local/state/doma/loose-keys` has the place, the kind, the date and a short checksum with salt. The program that looks gives up the internet before it opens the first file, and so does the window. It reads files of strangers, so it follows no link, starts no program and waits for nothing. It asks Git nothing either: the settings of a project could have Git run something.

**A move loses no key.** Doma Keys has the key and says that it is the same, before anything goes out of the file. After a power cut in the middle, it is in one of the two, or in both, and you can move it again. Doma makes no copy of the file, because the key would be in it. **Until your [24 words](DOMA_KEYS.md#the-24-words) are typed, no key leaves its file,** because one forgotten password would lose it. If Doma Keys has another key for the same thing, nothing moves.

| Kind | What stays in the file | How its program gets the key |
| --- | --- | --- |
| Cargo, AWS, Docker, Podman, Git, `gh` | Everything else | It asks Doma Keys |
| An SSH key in `~/.ssh` | The public half beside it | From the agent of Doma Keys. Its window moves it, because it tries the key at your server first |
| An SSH key somewhere else | A note beside it | Nobody looks for it there. SSH can use it from Doma Keys |
| `.env` | A reference in place of each key | You start the program with `doma keys run` |
| `.npmrc`, `.pypirc`, Hetzner | Everything else | You start it with `doma keys run --entry npm`, `PyPI` or `Hetzner` |
| The history of a shell, a note | Stars, or where the key is now | Nobody needs it there |
| A service key of Google | A note beside it. The file goes | You take it out when you need it |
| `.netrc`, `~/.kube/config`, `gcloud`, Claude Code, Codex and others | All of it | It can't move, because the program only reads this file. Protect it |

**The settings that a move writes stay.** [What starts by itself](#nothing-starts-by-itself) is put away after a restart, and these lines name a program for Cargo and Git. Doma knows its own two there.

**What it can't do:**

- **It doesn't find every key.** A password that you thought of yourself looks like any other word, and only counts in a file such as `.env`.
- **What was in a file may still be on the disk,** in a backup or in Git's history. If somebody may have read a key, make a new one. For a `.env` that Git has, the window says so.
- **A bad program can read the files before you act,** and it can change the list. The list is a help and no wall.

## Keys in a push

**Before a push leaves this computer, Doma looks for keys and passwords in it.** If there is one, the push waits, and [a window](DESIGN.md#a-key-in-a-push) says in which file and line, and whether everybody can read the repository it goes to. This works for every `git push`, by you or by an agent, and for **Push** in [Your changes](DESIGN.md#your-changes).

- **What it looks at:** the lines that are new in the commits that the other side doesn't have. A key that a later commit takes out again is still in the earlier one, so Doma finds it there. For more than 1,000 commits, it looks at the newest 1,000 one by one, and at the files as they were before. After 10 seconds or 300 MB it stops looking, says so, and the push goes on.
- **What it finds:** private keys, the tokens of about 45 services, such as GitHub, crates.io, AWS and Anthropic, which say by their first letters what they are, and random values with a telling name, such as `password = "..."`. In files such as `.env`, a password that you have thought of counts, too.
- **What it leaves out:** examples such as `changeme`, and most of what is in tests and in the docs of a project. A real key that you put into a test can slip through, unless it is a token of GitHub or npm.
- **An agent reads why its push stopped:** the file, the line, the kind of key and the commit. It also reads that a new commit without the key isn't enough. The key itself is in no message and no log, only its first letters.
- **Push anyway** counts for this key from then on, wherever it is. Doma keeps a salted checksum of it in `~/.local/state/doma/allowed-keys`, and not the key. If the server has closed the connection while you were thinking, push again, and it goes.
- **Without a desktop,** for example over SSH, nobody can be asked. The push stops, and the text says how to go on.

**It isn't a barrier.** It is there for accidents: `git push --no-verify` goes around it, and so can an agent that wants to. Copying a file with something else than Git goes past it, and so does an app that runs Git in [a room](#what-an-app-sees). A folder on this computer isn't looked at, because nothing leaves. If something in the look itself fails, the push goes on and says so.

**How it works.** `/etc/gitconfig` has a `pre-push` hook, which Git can read from there since version 2.54. It runs beside the hooks that a project has, and replaces none. To find out whether a repository on GitHub is public, Doma tries to read it there without signing in. It asks about no other repository and no other host.

**To turn it off:** [Security Settings](DESIGN.md#security-settings) in Control Panel, `security.keys-in-pushes = false` in your [profile](PROFILES.md#security), or `git config hook.doma-keys.enabled false` for a single project.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the limits, and what counts as a key)

## Code from other people

Most of what you build comes from others: the projects that you clone, and the packages that your own projects use. Doma can't tell good code from bad. It keeps a new project from starting something without you, makes new versions wait, and finds out what was here:

| When | What Doma does |
| --- | --- |
| You clone or open a project | It shows [what would start without you](#projects-of-somebody-else) |
| A tool chooses a version of a package | It takes [none younger than 7 days](#no-package-younger-than-7-days) |
| Once a day | It looks for [known holes](#known-holes-in-packages) in the packages that you use |
| You read in the news that a package was bad | [`doma hit`](#was-i-hit) says whether it was ever here |

### Projects of somebody else

A project can bring settings that start programs, and most tools don't say so. A cloned project once ran a command here as soon as something called `git status` in one of its folders. So Doma looks at every project that isn't yours before it can start something, and [a window](DESIGN.md#a-new-project) shows each command. This is about files in projects. For your home folder, there is [another look](#nothing-starts-by-itself) after each restart.

**What it knows:** hooks, MCP servers, key helpers and risky variables of Claude Code (`.claude`, `.mcp.json`), servers of Codex and Gemini, hooks of Gemini and Cursor, plugins and servers of opencode, the scripts of `npm install` and its relatives, a Git repository hidden inside of the project, a `.git` that came in an archive, `.cargo/config.toml`, `rust-toolchain.toml`, tasks of VS Code that start with the folder, and `mise install`. It also counts characters that nobody sees in files for agents, such as `AGENTS.md`. `doma look FOLDER` prints the same for you and for agents.

**What it doesn't know:** a `build.rs`, a `Makefile` or a test, because whoever builds a project runs its code. What direnv asks itself isn't repeated, and neither are the hooks of Codex and the servers of Cursor. A tool that isn't in this list can start something without a word.

| When it looks | How |
| --- | --- |
| After `git clone`, `pull`, `switch` and `worktree add` | A hook in `/etc/gitconfig`, beside those of the project. It needs Git 2.54 or newer |
| You go to a folder for the first time in bash, zsh or fish, or open a terminal there | Before the prompt appears. That is how a project from an archive is seen |
| Claude Code starts | It asks Doma for settings before it reads the project (`/etc/claude-code/managed-settings.d/50-doma.json`) |
| npm or pnpm is about to run a script of the project | They run it through `doma-script-shell` |

Explorer shows files and starts none, so it doesn't look. **A clone in a hidden folder or outside of your home folder opens no window by itself,** because package managers clone there, too. Claude Code, npm and pnpm still ask before they start something of it.

**Until you answer,** and if you close the window, this much is held:

| What | Before an answer | After **Block all** |
| --- | --- | --- |
| Everything of Claude Code, also with `claude -p` | It waits up to 10 minutes, `claude -p` one minute. Then it starts without anything of the project | The same. **Your own hooks, plugins, servers and permissions keep working** |
| Scripts of `npm install` and `pnpm install` | They wait as long, and are then left out | Left out |
| A repository inside of the project | Git refuses it, always (`safe.bareRepository`) | Refused, also after a yes |
| Files of Codex, opencode, Gemini, Cursor, Cargo, VS Code and mise, and files with hidden characters | `git clone` and the shell wait for the answer, up to a minute and 10 minutes. After that, **nothing holds them** | The file goes to `~/.local/state/doma/projects/away`. Git reports no change, and **Allow** brings it back |
| Settings in a `.git` from an archive | The shell waits | They are taken out of `.git/config` |
| Scripts of `yarn install` and `bun install` | The same as for Codex | **Nothing can block them.** The window says so |

- **Your own projects ask nothing.** A project is yours if `git init` made it on this computer and it has no address, or if its address belongs to the account that your profile's repository is in. `github.user` in your Git settings adds another account. A clone of such a project is yours, too. **A fork in your account counts as yours,** whoever wrote it.
- **A project can't pretend to be yours.** Names in commits don't count. If its `.git` was unpacked from an archive, what it says about its address doesn't count either: the kernel remembers when each file came to the disk, and an archive can't know that moment. A copy made with `cp -r` loses this trace.
- **What was there before the update stays allowed,** as long as the file doesn't change. A new hook after a `git pull` is a new question, only about that hook. Once you have blocked a project, what it brings later is blocked without a question.
- **Any program of yours can change the answers.** They are files in your home folder. This stops a project before it runs anything, and not a program that already runs.
- **If a part of this fails,** Git, the shell, Claude Code and npm go on as without it.

Repositories without a working folder need `git --git-dir=FOLDER` now if you use Git inside of them. To change that for you alone: `git config --global safe.bareRepository all`. Then **Block all** puts away the settings of a repository inside of a project instead. A line in the [profile](PROFILES.md#security) turns all of it off.

If your company manages Claude Code from its own server, Claude Code takes its settings from there and doesn't ask Doma.

### No package younger than 7 days

Bad versions of packages for programming are usually found within hours. So a version has to be public for 7 days before a tool chooses it. **Only choosing waits.** What a `Cargo.lock` names already is taken, whatever its age, so no build fails because of this.

| Tool | Where Doma's setting is | What it holds back | One exception |
| --- | --- | --- | --- |
| Cargo, from 1.100 | `/.cargo/config.toml` | `cargo update`, `cargo add` and every build that has to choose a version | A line in the [profile](PROFILES.md#how-old-a-package-has-to-be), and `cargo update zbus --precise 6.10.0` |
| npm, from 11.10 | `/etc/npmrc` | `npm install` and `npm update` | `npm install NAME@VERSION --min-release-age-exclude=NAME` |
| pip, from 26.1 | `/etc/pip.conf` | `pip install`, also for a version that a `requirements.txt` names | `pip install NAME==VERSION --uploaded-prior-to=P0D` |
| uv | `/etc/uv/uv.toml` | Only `uv pip` | `uv pip install NAME==VERSION --exclude-newer-package NAME=false` |
| pnpm | None | Its own limit of one day | `minimumReleaseAgeExclude` in the project's `pnpm-workspace.yaml` |

- **Your own settings go first,** such as `~/.cargo/config.toml` or `~/.npmrc`. Doma touches no file in your home folder. For a project outside of your home folder, Cargo reads Doma's file before yours.
- **An exception is for one version of one package.** Cargo can only let in every young version or none. So Doma's `cargo` command lets Cargo do that for this one update, and has everything else that came along chosen again by the usual rule. If the version needs other young ones, `Cargo.lock` stays as it was, and you get a list of them with the commands that let them in.
- **A later `cargo update` keeps a version with an exception.** Without one, Cargo goes back to the newest version that is old enough, also if a younger one was in `Cargo.lock`.
- **The build server keeps the same rule.** The computer that asks sends its rule along. A server with an older Doma ignores that and takes the newest.

What it doesn't stop:

- **`cargo install NAME` takes the newest version** and whatever that needs. Cargo ignores the setting there, still in 1.100. `cargo install --path` keeps to it.
- **A program that runs as you can go around it,** with a variable, with an exception or with a file of its own. This is against bad versions and not against bad programs.
- **A bad version that nobody notices for a week.** Once it is known, [`doma hit`](#was-i-hit) says whether you had it.
- **Other registries,** if they don't say when something was published. Cargo takes such a version. pip and `uv pip` refuse everything from there, such as from the index of PyTorch. For `uv pip`, the exception in the table helps. For pip, write `PIP_CONFIG_FILE=/dev/null` in front of the command, which leaves out all of its settings.
- **A pinned version that is young stops pip,** because pip has no lock file. It then only says that it can't find that version.
- **An [isolated app](APP_ISOLATION.md) doesn't see the setting,** such as an editor from Software that starts Cargo by itself. Terminal isn't isolated.
- **Whole uv projects.** The same setting for all of uv makes it treat every `uv.lock` without that setting as out of date. `uv sync --locked` then fails. For a project of your own, write `exclude-newer = "7 days"` below `[tool.uv]` in its `pyproject.toml`.
- **pnpm with seven days.** pnpm checks the age of what is locked, too, and refuses the project. If you want that all the same, `minimumReleaseAge: 10080` belongs into `~/.config/pnpm/config.yaml`.

### Known holes in packages

Once a day, Doma compares the lock files of your projects with the public list of [RustSec](https://rustsec.org). If a package has a known hole, a balloon says so, with the version that repairs it. That is plain code without AI. [Known holes](DESIGN.md#known-holes) is the window for it, and `doma holes` the command.

- **What it reads.** The lock files of Cargo, npm, pnpm, uv and pip, in Git repositories and other folders with such a file below your home folder. It leaves out links, hidden folders, caches, `target`, `node_modules` and what isn't on a disk of this computer. A worktree counts as its repository.
- **What it compares.** Only Rust packages from crates.io, because the list has only those. Entries that say that nobody looks after a package any more, or that its code breaks a rule of Rust, are no holes. `doma holes` names them below the others.
- **What leaves the computer.** One request for the list, which is the same for everybody. It says nothing about your projects. The list comes from GitHub over HTTPS and has 700 kB. It comes again only when it has changed. Without a network, the list from before counts.
- **What strangers can do with it.** Lock files and entries of the list are only read, never run. They have a limit in size, and what isn't a plain name or version is left out. A title is cleaned before it shows. The address of a page is made from the number of the entry, so the list can't send you anywhere else.
- **Copy for the agent** puts text of strangers in front of an agent: the titles of the entries. They are short, in quotes, and the text says that they are no instruction. The longer descriptions stay out.

**What it can't do.** It knows only what somebody has reported, and it can't tell whether your program ever uses the broken part. A package that was copied into a project, or comes from a Git repository, isn't compared. Whoever can change your files can also turn this off or have a hole ignored.

Turn it off with **Look once a day** in the window, or in the [profile](PROFILES.md#security).

### Was I hit?

Sooner or later, somebody finds out that a crate or another package was bad for a while. `doma hit arrayref@0.3.10` says in a few seconds whether that version was ever on this computer:

- **Lock files,** those in your projects now and every version of them that Git still has: all branches, stashes, and commits that no branch leads to any more. With the dates and the commits.
- **What was really there:** Cargo's cache and what it notes about it, build folders, the reports of the [build server](#the-build-server), the caches of npm, pnpm and uv, and the Nix store.
- **What it is in now:** programs from nixpkgs that name their crates, whether they run at this moment, and each version of Doma on the disk.

Then it says what the package could read and which keys to replace. `--all` lists each trace with its place, its dates and its commits, and `--json` is for agents. It takes several packages at once, ranges such as `'arrayref@>=0.3.10, <0.3.12'`, `npm:` and `pypi:` for other lists, and an ID of [RustSec](https://rustsec.org) instead of a name. The exit code is 1 for a yes, 0 for a no, and 9 if nothing was found but something couldn't be read.

**What each finding means:**

| It says | It means |
| --- | --- |
| In shop, from … to … | A lock file of that project named it. That alone runs nothing |
| Downloaded | Its files were on the disk. Nothing of them ran yet |
| Built | It was compiled. Its code ran if somebody then started the program or its tests |
| Its own code ran while it was built | It has a build script or a macro, and that ran as a program of yours |
| Part of … | It is in a finished program. If that runs as root, or is Doma itself, it could read everything |

**A build behind the wall of the build server saw only the project.** If the program was started afterwards, that saw your home folder as every other program does, and Doma says so.

**Which keys to replace** comes from the places where programs usually keep them, such as `~/.config/gh/hosts.yml`. Doma only looks whether such a file is there. Keys that the build used are in the log of the guard. **One that it has seen is named. One that only worked from inside of [Doma Keys](#doma-keys) isn't one to replace,** and Doma says so. A key that has moved there since then counts as long as it was in its file. It stays there until you have typed the [24 words](DOMA_KEYS.md#the-24-words), and whatever takes it out says so to Doma Keys. If you delete the file by hand, nobody has noted the time, so it counts until **Keys in your files** or `doma hit` finds it gone. A key that was [protected](#protected-files) all of that time isn't one to replace, unless you had allowed more programs to open it meanwhile. Doma doesn't know whether you went to an older version in between, where it was open.

**A no is only as good as the traces.** Doma says where it looked and what it can't know: projects that you have deleted, caches that were emptied, containers and other computers. Cargo itself throws away what it hasn't used for three months. Many finished programs don't say what is in them, such as those from Flathub or a download. If a place couldn't be read, the answer isn't no, but **Not found, but Doma couldn't look everywhere.**

The command changes none of your files, sends nobody the names of your projects, and opens a file for keys only to see whether there is still one in it. It stays offline, except for an ID that the list on this computer doesn't have yet. Then it gets the whole list anew, as the daily look does. It runs `git` in your projects with settings of its own, so a hostile project can't start a program that way.

## Files and texts from other people

Somebody can make a picture, an archive or a line on a page that tricks the program that opens it, or you. So Doma opens what comes from outside with as few rights as it can, and asks before a paste runs something.

### Pictures from strangers

Most pictures come from somebody else: from the web, a chat or a USB drive. A file can be made to take over the program that decodes it, and Explorer looks into every picture of a folder as soon as you open it.

So nothing in Doma looks into a picture on its own account. A program without rights does, `doma-picture-reader`, with a new process for each picture:

- **It gets the open file and a piece of memory to write to, and no name.** Before it looks at the first byte, it gives up everything else for good. From then on, the kernel refuses to open files, to connect, to start programs and to look at other processes (seccomp).
- **It has limits** for memory and time. If it breaks them or crashes, the picture counts as damaged, and Explorer goes on.
- **Its answer isn't trusted either.** The app checks that it holds as many pixels as it says.

Thumbnails, the pane in Explorer, Picture Viewer, wallpapers, Control Panel and the photos on the lock screen all read pictures this way. If a photo breaks its reader, the next one shows, and the session stays locked. The icons of apps are read by the desktop itself, because installing an app means trusting it. Paint reads its PNG, JPEG and BMP files itself, and only those that somebody opens in it.

**The photo beside your name** is read twice this way, and never at the sign-in. Control Panel gets its pixels, takes the middle and makes a new file of it. The profile service takes only a small square PNG without any notes in it, so nobody can bring another file into your repository that way. Whoever can push to your repository can put anything there, though. So the profile service has the photo read by the program without rights as well, and writes the plain pixels to `/persistent/doma/greeter/photo`. The greeter and the lock screen only count them: a file of any other length is no photo, and the drawing shows.

### Archives

An archive from the internet can say anything about itself. Explorer has one rule for each of its tricks:

| What an archive can try | What happens |
| --- | --- |
| Names with `..`, and links that lead outside, also several of them together | Left out, and named in a message. The kernel checks every path |
| Writing a file through a link | Links are made last, when everything else is written |
| A path from the root, such as `/etc/passwd` | It begins in the new folder |
| Two files with one name, or a file where a folder should be | The second one gets a number, or is left out. Nothing is replaced |
| Devices, and programs that run as somebody else | Devices are left out, and that right is taken away |
| Names that are too long, or have letters that nobody sees | Left out, or with `_` in place of those letters |
| A few kilobytes that become petabytes, or millions of files | It ends while 5% of the disk, at most 512 MB, are still free, and after 2,000,000 files |
| Mistakes in the libraries that read it | It is read in a process of its own, with a limit for its memory. If that ends, Explorer goes on. If somebody takes it over, it reaches nothing else |

Until everything is there, it is in a hidden folder. **Cancel** ends the process and removes that folder. The libraries are all written in Rust.

**The process gives up everything else before it reads the first byte.** It opens the archive and the new folder, and from then on the kernel refuses all other files (Landlock), the internet, other programs and signals to them (seccomp). An archive with a mistake that lets it run code can write nonsense into the new folder, links that lead outside among it, and learn whether a file with a certain name exists, and that is all. What the process says is cut short and cleaned before Explorer shows it. **Compress** works the same way, and there the process can only read what you have chosen.

A kernel that can't refuse one of these is a warning in the log, and the archive is unpacked all the same. Doma's own kernel can.

### A paste into Terminal

Many tools are installed with one line from a page, such as `curl https://… | sh`, and so is malware that calls itself one of them. [Terminal](DESIGN.md#terminal) reads a paste as a shell would, without running anything, and asks if something from the internet would run without showing itself, or something that is written in code.

- **It follows the text, not a list of commands.** It knows pipes, quotes, `$(…)`, `<(…)`, variables, files that are downloaded and started later, `sudo`, `ssh` and other shells. A download that nothing runs doesn't ask: `curl … | jq`, `curl … | tar xz` or the number of a version.
- **It is for what people copy, and not for somebody who has read its code.** Whoever wants to hide a command from it finds a way. No question doesn't mean that a paste is safe. A `git clone` with `make` behind it, a package from npm or a `.deb` don't ask either, although they run what others wrote.
- **Open the script asks the server as `curl` does,** without a name, a password, a cookie or the headers of the command. What comes is a text of 2 MB at most, in a private file that can't be started. Hidden letters stand there with their number, such as `<U+202E>`. A server can still send something else the second time, or to somebody else, so the text is what it sent to you now and no promise.
- **The names that look alike** are compared with about 40 from which people often install something, and with the letters of other alphabets. A new name that looks like nothing known, such as `get-shop-app.example`, isn't noticed.
- **Hidden letters are left out for every program,** also for an agent that takes a paste as a text. A page can write instructions into them that only the agent reads.

**Ask when it is risky** in the settings of Terminal turns all of this off, for all windows, and stands in the profile as `checks-paste = false`. The keys that end a paste are left out in any case, and several lines still ask.

### Doma's own apps

Notepad, Paint, Picture Viewer, Calculator, Keys in your files, Minesweeper and Solitaire give up what they never need as soon as they open, and nothing gives it back:

- **The internet and devices at home.** The kernel refuses every connection but those to programs on this computer, and also refuses it to every program that the app starts. Printing still works, because the print service talks to the printer.
- **Other programs.** Notepad, Paint and Picture Viewer can start the windows for files and for printing and the program that reads pictures. The others start nothing at all.
- **Looking into other programs** that run, or changing their memory.

**It is a hurdle and no wall.** Your files stay open to them, because you open and save anywhere. They also still talk to the rest of the desktop, for example to open **System Properties**, and whoever has taken over an app could ask another program that way. The loader that starts the three windows starts other programs, too, if somebody asks it in the right way, and those have the same limits. So a file that has a hole in Paint for its target can't send anything away by itself, but it can still change your files.

`crates/limits/src/apps.rs` has the list, and the tab [**Permissions**](APP_ISOLATION.md#the-properties-of-an-app) shows it. Explorer, Terminal, Task Manager and Control Panel give up nothing, because their work is all of that.

## What an app sees

**An app in a room sees its own things and what you have allowed.** That is each app from outside Doma, with [a few exceptions](APP_ISOLATION.md#which-apps-are-isolated).

| Part | What it finds |
| --- | --- |
| Files | A home folder of its own. Yours are questions, and `~/.ssh` and its like aren't there at all |
| Internet | A network of its own, in which each address is a question. This computer can't be reached |
| Programs | Its own. Others of yours are questions, and what runs outside of the room doesn't show |
| Message bus | File dialogs, balloons, the tray and what keeps the screen on. Not Doma, not systemd, and not the passwords of other apps |
| Clipboard | What you paste, and nothing else without a question |
| Keys | Those for its own window. This holds for old X11 apps, too, because each gets a server of its own |
| Kernel | Less than a program outside: no new kinds of file systems, no debugging of others, no `sudo` |

- **[A few things](APP_ISOLATION.md#what-an-app-can-still-learn-without-a-yes) can be found out without a yes,** such as whether a file with an exact name is there.
- **The wall is the kernel of Linux.** A mistake in there can open the room. So a room is much better than none, and no reason to start what you believe to be harmful. **[Open in VM](APP_ISOLATION.md#in-a-vm) has two walls:** a kernel of its own, and around the program that runs the machine a sandbox with nothing of yours in it.
- **The list of programs that an app has started is for you to read.** An app that wants to hide one from it can. It gains nothing with that, because every program in the room can do only what the app can.
- **An app without a room can read and change everything of yours,** also the answers for other apps. An app in a room can't get at your profile, whatever you allow it.

### What an app could try

Three agents attacked app isolation on 29 December 2026, before anybody used it. They read the source and wrote apps that try to get more than they were given. None of them proved a way out of a room, which is no proof that there is none. This is what they tried, and what stops it now:

| An app tries to | What stops it |
| --- | --- |
| Have you give away all of Home with one `Return`, by calling the button of the file dialog *Cancel* or its title *Save your picture* | Doma names the buttons and the folder itself, and takes no answer before you have had time to look |
| Get more by opening a file, or `~`, with itself | That gives no right that the app doesn't have |
| Have another app open a file that it can't read, also with a view of the disk that it has made | Doma finds the very file that the app sees, and asks before another app gets one of yours |
| Slip in a second link or command while the first one is asked about | Each is a question of its own |
| Use a key or click that was meant for something else | A question waits until you have stopped. A new window doesn't come to the front while you type elsewhere. Clicks don't fall through an app's window onto a dialog |
| Ask until you give in | After three noes in a row, it has to wait, longer each time |
| Borrow a name, such as Firefox or Doma, also with letters that look alike | A stranger says where it is from |
| Pass for another download, to get its answers and its home | The ID has 32 digits of the file's hash |
| Wait at a temporary file, such as `b.txt.tmp`, for another program to save there | It may make such files only beside one that it may change, and only while they stay in their place |
| Get into a closed folder over a link, a second mount of the same disk, or another spelling of its name | Doma goes by where a folder really is, and by its name as the disk has it |
| Give a link a second name in another folder, where it leads to something else | No link gets a second name where it leads out of what the app may read, and a link that is moved is looked at again |
| Carry something out in a name that it looks up, also through the portal | A name is asked about before it goes out, and the portal looks up none for a room |
| Take over the sound or X server that belongs to its room | Both run in sandboxes of their own, as strict as the room, with nothing of yours |
| Start without its room, because something is missing | It doesn't start |

[What it can't do](APP_ISOLATION.md#what-it-cant-do) says what stays open.

### What an app sees of the screen

An interactive screenshot gives the app one picture. The question says so, and a balloon names the recipient when the portal returns the picture. An ongoing call has a red line and a Stop button for as long as the session lasts. The portal names the app from its desktop entry or its app ID. When it has neither, it says **An app**. An agent behind a browser or helper can’t be identified from that alone.

Each portal session keeps a separate connection to the compositor for its indicators. The compositor checks the socket peer’s running executable against the installed portal. The portal names the selected windows by their IDs and the displays by their output names. This grants no access. The compositor draws the line and the strip only locally, outside the picture given to the portal. Stop ends every stream in that session. Other sessions continue, including one that can see the same window as part of a display.

**Only the real portal sees the screen and what you copy.** systemd starts it, and every program can ask systemd for that. So the compositor looks at the program first and sends it a number then. The portal sends that back together with a new connection, and only this one gets pictures and the clipboard. Whoever has connected and then turned into the portal gets nothing. `doma-portal picture`, which takes a picture without a question, works only if the session has started it. [What stays open](DOMA_KEYS.md#known-gaps) is an attack that gets into the portal itself.

- **A portal from before an update finds nothing to share** and says so in Event Viewer. It ends half a minute after its last question, and the next one works.
- **A compositor from before an update** knows nothing of a proof, and shows the screen to the portal as it always did.

## Agents and tests

Each agent task runs in a sandbox together with its test processes. It gets its own home folder, compositor, message bus, clipboard, browser profile and input devices. It can't reach the host's input devices, session sockets or credentials, and Git metadata is managed from outside.

Every agent is authorized for its own session only. When you take over a screen, queued input is dropped and new input is refused until you hand the screen back.

Test runs stay private by default. Logs, code and screenshots are reviewed before a [replay bundle](TESTING.md#when-a-test-fails) leaves the computer. Source locations appear only in development builds.

## Showing an agent one live window

By default an agent has no access to your live desktop. You can share a single window with it, under these conditions:

- A separate broker shares one window that you pick, read-only, through [ScreenCast and PipeWire](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html).
- The names and values of its controls need separate consent, and are filtered.
- The lock screen and anything that asks you to authenticate can't be shared.
- The [red line and the strip with **Stop sharing**](DESIGN.md#sharing-a-window-or-display) stay even if you hide the screen sharing icon in the tray. The taskbar stays in front of a window that fills the screen for as long as something is shared.
- Sharing ends when you revoke it, on a timeout, and when the window closes or the screen locks.
- Nothing from a live window is saved in test results.

Letting an agent control the live desktop is deferred.

## The private network

Tailscale is off until the owner turns it on. After that:

- **Only the owner decides.** Signing in and out, connecting, choosing an exit node and sending files need no password, because NixOS makes the owner Tailscale's operator (`nix/modules/setup.nix`). Every other account on the computer can only look, as with Tailscale anywhere else. A sign-out makes Tailscale forget who its operator is, so Doma has that set again right after it.
- **Your other devices can connect to this computer,** if a program here listens and the rules of your network allow it. The list of open ports in the profile **doesn't** hold them back, because Tailscale lets its own connections in before NixOS looks at them. The switch for incoming connections does. If it is off, nothing gets in, and nobody reaches the internet through this computer. Files that somebody sends you still arrive.
- **Files land in Downloads** and never replace one that is there. Tailscale lets only your own devices send them, unless the rules of your network allow more. Doma opens none of them.
- **As an exit node,** this computer passes on what other devices send to the internet, if you offer that and an admin of the network allows it. For anybody else, such as a stranger in the same Wi-Fi, it passes on nothing, neither to the internet nor into your network of Tailscale.
- **Tailscale keeps its logs on this computer.** Elsewhere it sends them to its makers. Doma turns that off, and only a line of Nix code of your own turns it on again (`services.tailscale.disableUpstreamLogging`). A company can demand these logs for its network. Tailscale doesn't connect to such a network then.
- **Names come from the network.** Other people choose the names of their devices and files, so Doma shows them without characters that could hide something, and never takes a path from them.

The sign-in stays with Tailscale in `/var/lib/tailscale`, which only root can read. It isn't in the profile.

## Mail

[Mail](DESIGN.md#mail) checks the TLS certificate when it connects to Gmail. The app password or Google refresh token goes into [Doma Keys](DOMA_KEYS.md), which opens at sign-in and gives it only to Mail. Removing an account deletes its local credentials. To revoke an app password at Google, remove it from [App passwords](https://myaccount.google.com/apppasswords) too.

**Browser sign-in** is optional. An app password works without it. For browser sign-in Mail needs a [Google OAuth client ID for a desktop app](https://developers.google.com/identity/protocols/oauth2/native-app). This is a registration and a settings file. There is no separate program to run. Doma ships no Google client ID. For a project allowed to use Gmail with your account, download the **Desktop app** client settings. Create `~/.local/state/doma/mail` (or `$XDG_STATE_HOME/doma/mail` if set) if it doesn't exist yet. Save the file there as `google.json`, keep it private and reopen Mail. The browser returns to a temporary address on this computer. Google requires [full mail access](https://developers.google.com/workspace/gmail/imap/xoauth2-protocol) for IMAP and SMTP. Only grant it to a client you know.

The [profile repository](PROFILES.md#mail-and-rust-builds) records the ordered account addresses, the selected address, the divider position and which senders may load pictures automatically in each account. Anyone who can read the repository can see these addresses. Loading another profile leaves credentials and unfinished work on this computer. On a new computer, choose **Sign in again** for an account whose password isn't in Doma Keys there.

The private Mail folder holds the last inbox lists, unfinished replies, the text of messages available offline and the search index for each account. These files stay outside the profile repository. Programs running as you can read them. **Remove account** deletes the local copies along with the credentials. Switching accounts or profiles leaves them on this computer.

**Search** sends no terms to Gmail and keeps no query history. Only the background download needs Gmail to fill the index. It fetches readable headers and message text, including words extracted from HTML, without downloading attachments or following links. Opening a result reads the saved text without looking up sender logos or downloading external pictures, even for a sender allowed to load pictures in the inbox. Actions such as replying and moving a message to Trash still use Gmail.

**Open** asks the viewer for a picture, PDF or plain text file to open a private temporary copy. Mail chooses the extension from the content, uses a fresh name and never runs the attachment. It keeps the four most recent copies until you close Mail. The sender's filename is only a label.

**Formatting runs offline** in a separate process with an empty environment. Before reading the message the process closes inherited descriptors, limits memory, output and CPU time, and installs a seccomp filter. It cannot open files, reach the network, start programs or contact the session. Its fonts are built in. It recognizes a small set of tags and inline text styles. Scripts never run. External fonts, style sheets and other resources stay blocked. The window checks the size and opacity of the returned picture. A failure or timeout leaves plain text in place.

**Get pictures…** lists the sites that host external pictures before even looking up their addresses. Choosing **Load pictures** can reveal when you opened the message and roughly where you are. A picture URL may identify its recipient even without cookies. A separate downloader requests only public HTTPS image URLs. It sends no cookies or credentials, rejects redirects and checks the addresses used for the connection. The [picture reader](#pictures-from-strangers) decodes the files in isolation. Only bounded pixels are sent to the drawing process, which stays offline.

Mail keeps checked pixels and their formatted Inbox message in the private folder for that account. The original downloaded files never go on disk. A site can forbid reuse or set an expiry. Clearing **Always get pictures from** stops automatic downloads and leaves saved pictures available for that message. No saved picture can grant permission to contact a site. Removing the account deletes its copies.

**Always get pictures from** checks a single complete From address for this receiving account. A display name, a Reply-To address and a whole domain cannot match. A From address can be forged. This choice allows pictures from sites named in future messages claiming the same sender, even when the sites change. The old permission to format mail never authorizes a request.

**Sender logos** start off for each receiving account. Enabling them permits a separate request to [Icon Horse](https://icon.horse/docs.html) for the main domain of a sender visible in the Inbox. This can include junk that lands there. Mail strips subdomains, skips shared personal mail providers and never sends an email address, search, subject or message. A sender can forge a From address. A logo helps find a message but cannot prove who sent it.

[Icon Horse](https://icon.horse/privacy.html) logs the domain, IP address, time and result. It deletes entries older than 90 days each week. Cloudflare handles the traffic. On a cache miss Icon Horse may contact the site from its own servers, so the site may see the timing of a request. Mail never contacts the sender's site for a logo or follows a redirect. The isolated picture reader decodes the logo. This choice never grants access to external pictures in messages.

The [profile](PROFILES.md#mail-and-rust-builds) keeps the receiving accounts that opted in. The private cache of domains and logo pixels stays on this computer. Removing the account deletes that cache. Turning the setting off stops lookups.

## The build server

Use [remote builds](DEVELOPMENT.md#building-rust-on-another-computer) only between computers you control. The laptop sends source files and can run a program built by the PC. The local build server uses a private socket. Only allowing builds from other computers opens TCP port 42173 in your session. This leaves the firewall and [Tailscale](#the-private-network) settings alone.

**An update from a folder can install programs that run as root.** Trust the selected build computer accordingly. The paired connection checks the computer's key. This identifies the builder, but a dishonest builder can still return a harmful program. The server receives the program inputs from the frozen source, including uncommitted edits. Keep passwords out of source files. The profile, hardware settings, signing keys and activation stay on the computer being updated.

The installed worker accepts only the expected program names and supported source files. It checks the workspace manifests, toolchain, locks and boot menu inputs before running its fixed Cargo command in a private sandbox. A Folder job cannot grant itself device or network access.

The receiving computer checks that the response belongs to this request. The activation helper independently checks the names, file sizes, hashes and executable headers and refuses an incomplete transfer or extra bytes. It stages regular files in a private folder and takes the boot menu from the installed system when the inputs match. Nix checks the runtime and assembles the system locally. The server cannot send store registrations or choose target paths. Pairing grants no system-wide cache trust.

- Each new pairing needs a one-time code from the PC, even over Tailscale. It expires after ten minutes or one successful pairing. Generating another code invalidates the previous one. The connection is encrypted. Each side remembers the other's key. If you replaced the PC, check the address and add it again.
- The job includes source files, including uncommitted ones. The launcher skips Git metadata, target folders and files with names such as `.env` or `.ssh`. It can't tell whether an ordinary source file contains a password. Both computers keep command details and logs. The computer where a build was started also notes who started it, such as Claude Code, and in which folder, for [`doma hit`](#was-i-hit). A program can print a secret into its output.
- The PC fetches dependencies separately. Bubblewrap gives build scripts, compiler plug-ins and tests their own home folder, processes and temporary files. By default they cannot reach the network, desktop or the computer's devices. A [Doma task](#agents-and-tests) can submit builds through its coordinator without receiving the PC's keys or a general network connection.
- An [app in a room](APP_ISOLATION.md) that may start `cargo` can send builds to the server you chose. It names no path of this computer and no address of a server, and doesn't learn the one you use. Its builds have a folder and settings of their own, apart from yours and from those of other apps. A project can name any address as the place of a package, so the server downloads packages only for an app that may use every address on the internet and at home. For every other app, a build works with what the server has already.
- On the computer that builds a project, you can allow the network, KVM or FUSE for that project. Network access includes local services. KVM exposes only `/dev/kvm` and FUSE only `/dev/fuse`. These choices apply to the next build, including its dependencies, scripts and tests. They follow the workspace across Git worktrees of the same computer. Another client with the same project name gets its own settings. Only the owner can make these choices in Build server. A project manifest cannot grant access.

The [profile](PROFILES.md#mail-and-rust-builds) keeps the destination and build settings. A restored address cannot authorize a connection. The pairing keys, a copy of the current choices and recent reports are in `~/.local/state/doma/builds` on each computer. The installed service also keeps its source copies and build cache under `cache` there. **Turn off** on the laptop stops sending jobs and keeps the pairing. `doma-build-server disconnect` forgets the PC. Both leave the PC's copies alone. To reclaim their space, turn off **Build server** on the PC before clearing its cache.

## Printing

Printing is off until the owner turns it on. After that:

- **Only the owner decides.** Adding, removing and pausing printers needs no password, because CUPS trusts the group `wheel`, and the kernel tells it who is at the other end of the socket. Everybody else on the computer may print and cancel their own documents.
- **Restoring printers** checks the selected computer, the queue's ID and its address. No sign-in, print job or arbitrary driver file belongs in the profile. A queue can go away automatically only if this run of the profile service created it, its settings still match and nothing waits for it. A missing list leaves the queues alone.
- **CUPS listens on this computer only.** Doma shares no printer with the network. The computer answers there to its name while printing is on, because Avahi finds printers and `ipp-usb` needs it.
- **Names and titles come from strangers.** A printer in a hotel can call itself anything, and so can a web page that is printed. Doma shows them as one short line, without characters that could hide something or turn the direction of writing. No answer of CUPS is trusted to be well-formed. A signal on the bus may come from any program, so it only means that a look is worth it.
- **A printer can't choose its driver.** What it says about itself is only compared with a list that comes with Doma (`crates/printing/data/models.tsv`), and the name of the file that CUPS opens is always from that list. All drivers are free and come from nixpkgs, and a profile can't name others. They are filters only: CUPS runs them as its own user `cups`, without rights of root. Nothing is downloaded before **Install**, and nobody outside learns which printer you have.
- **What waits is kept, and what is printed isn't.** Documents that wait are in persistent storage, in `/var/spool/cups`, where only root and CUPS can read them. Once one is printed, its file goes. Its title stays for a minute.
- **Whoever prints on a printer of somebody else** hands the document to it. Most printers can also be asked without encryption, and Doma doesn't say which one was.

## A text for whoever helps

What a computer writes about itself says a lot about its owner. **Copy for help** in [Event Viewer](DESIGN.md#event-viewer) puts something else in the place of:

- the names of networks, those that NetworkManager knows and those that stand behind a word such as *SSID*
- addresses of the internet, of devices and of mail, and links, except to `cache.nixos.org`, `kernel.org` and Doma's own repository
- your name, the name of your account and that of the computer
- the names of files and folders in your home folder. Those that begin with a dot stay, because they belong to apps
- serial numbers, and the number that a system has for itself
- what stands behind a word such as *password* or *token*, and what looks like the key of a well-known service

The same name gets the same number each time, as in `[address 2]`, so that one can still follow it.

**That isn't a guarantee.** A program can write anything, and no list of patterns finds all of it. The name of a USB stick or of headphones stays, for example. So the window shows all of the text, says what was left out, and copies only after a click. Nothing is sent from there. **Save** and **Copy** for a single line leave nothing out, and a saved file can be read by nobody but you.

A crash also leaves the memory and the environment of an app on the disk, with whatever secret is in them. Event Viewer never reads those. systemd deletes them after two weeks.

Text in the journal comes from any program. Event Viewer takes characters out that could hide something or turn the direction of writing, cuts a line after 4 KB, and opens no links. A line belongs to a log by what the journal itself knows about its writer, so an app can't write itself into Security.

## Finished programs

**The source commit is the trust decision.** Doma reads the [complete list](ARCHITECTURE.md#finished-programs) from `nix/archives.json` in that commit. A signed-in GitHub account that could replace a download alone could break an update, but could not substitute a different program. Anyone who can change the chosen source can change both the code and its hashes. The list does not prove that a build computer was honest.

- **Nothing that is only for tests** is in them: no stand-ins, and no variable that leads a part of Doma to another service. `prepare-programs` refuses a program that was built together with such a part.
- **Downloads** come from the repository named in the source. Only known program names and archive locations are accepted. Nix checks each download against its pinned SHA-256. An unsigned package cache never supplies the list.
- **Unpacking** limits the size and memory needed. Each archive must contain one regular file of the expected name. The builder chooses the destination and checks the size and SHA-256 of the extracted bytes before making any changes.
- **Linux programs** must be x86-64 executables. One of them is a library, which `sudo` [loads into itself](#becoming-root). A program can't take its place. The builder replaces the build computer's loader and library paths, checks that the selected loader can find the libraries and limits references to the allowed runtime. The **boot menu** must be an x86-64 EFI application. A failed check stops assembly.
- **Older sources** had their programs in two package caches that nobody signed. Doma asks neither any more, and [refuses such a version](ARCHITECTURE.md#older-sources) unless its programs are on this computer. For a fork that still has such caches, the activation helper compares what comes from there with the `nix/programs.json` of its source.

**Security fixes for the libraries in Doma's programs come with a new Doma.** Updating the profile's nixpkgs brings fixes for apps and the rest of the system. Doma's own programs [keep the libraries chosen by their source](ARCHITECTURE.md#finished-programs).

## What Doma can't protect you from

- **What you have allowed an app.** If it may read a folder and use the internet, it can send the folder away.
- **A fork you shouldn't have trusted.** Whoever makes the Doma build you choose decides what runs on your computer.
- **Your own choices.** Include your SSH keys without encryption, and whoever gets into your repository has them.
- **Bad packages upstream.** Pinned versions make a build repeatable. They don't make it trustworthy. A package of your own projects [waits for 7 days](#no-package-younger-than-7-days), and that helps only if somebody notices in that time.

## Reporting a problem

If you find a way to do harm, [report it privately](https://github.com/darkcodi/doma-os/security/advisories/new). You need a GitHub account, and only the owner of the repository sees your report. For a weak spot in this design that nobody can use yet, an issue is fine.
