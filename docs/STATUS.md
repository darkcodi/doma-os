# Status

What works in version 0.3.0, on 31 December 2026, what doesn't, and what only the owner can try. This page says only what somebody has seen running.

**One real computer runs Doma: the owner's ThinkPad.** Everything else was seen in virtual machines and on virtual screens. Doma was installed on the ThinkPad on 26 December, in a way that [is gone now](DECISIONS.md#computers-and-installation) and not from a USB drive. There, the screen is bright enough, the keys for the volume and the brightness work, closing the lid puts it to sleep, opening it leads to the lock screen, and Wi-Fi works before and after.

## Apps without a build

Since 27 December 2026, [apps are beside the system](ARCHITECTURE.md#the-app-layer), and the menu before the start [has a line for each commit](ARCHITECTURE.md#from-the-menu-before-the-start). **No real computer has run any of it yet.** This is what virtual machines have shown, with the real Nix and the real helper:

| What was seen | Repeated by |
| --- | --- |
| An app is installed with one click and opens. The system and the menu before the start stay as they were. It goes away again, and 19 come at once. A service still goes through a build | An older `vm-switch` passed. The one of today installs one app and goes to a finished version with a service. It hasn't run yet, and nothing builds the next version on a whole computer any more |
| The README's example, up to a second computer with the very same set of apps | A longer `vm-story` passed. Now it only gets everything back from a commit, and the clicks before that are the case `story.animation-studio` on a virtual screen |
| Four commits, three of them with the same system. Each was chosen in the menu, and had its app, its wallpaper and its service after signing in. A start without a choice, **Return** and changes that weren't committed led to the right place. An update that didn't start gave way, and the profile stayed the newer one | An older `vm-commits` passed. The one of today has two commits with a system each, one choice and one **Return**, and hasn't run yet. Every other way is in `arrive.rs` and `notes.rs` of `doma-profile-service`, with stand-ins |
| The power fails right after an app was installed, and six times while one is on its way. Each time, the computer has the apps from before or the new ones, all of them complete, and gets the rest after the sign-in. An app is removed without a network, although Nix has cleared away everything that nobody needs. Sets that are too old go | An older `vm-apps` passed. The one of today cuts the power once, in the moment in which the app is there, and hasn't run yet |
| After an installation from the offline image, apps come and go without a network | An older `vm-install` passed. Nothing repeats it: the one of today ends once the new computer has its app |

**It isn't as fast as it should be yet.** Right after a start, an app was installed [after 5.6 seconds](PERFORMANCE.md#what-an-app-costs), and later after 4.4. The budget is 3.

Virtual screens have shown the windows, with a stand-in for Nix. Of the 156 cases there, 154 passed on 27 December. `tasks.end` and `viewer.from-explorer` counted one wakeup more than they allow. The start of the computer, the notes about versions and everything that can go wrong with an app have tests of their own, also with stand-ins.

**Nobody has tried:**

- anything of it on the ThinkPad or the PC: the number of a version in the memory of a real firmware, a real download, a large app such as Blender, or a connection that costs
- the update from 0.2.1. From 0.2.3, an older `vm-real-update` did it, with a made-up GitHub
- Steam, or another app that needs a part of the system, with the real Nix
- the installer and both images, with their apps in a set
- an update of nixpkgs that waits for a restart, with apps installed meanwhile
- `nix run .#check` as a whole

## Apps that ask

[App isolation](APP_ISOLATION.md) was built in the night of 29 December 2026. **No real desktop has run it yet,** and the owner hasn't seen it. This is what tests and virtual screens on his PC have shown:

| What was seen | Repeated by |
| --- | --- |
| On a whole NixOS in a virtual machine, a new Wayland app and a new X11 app ask at their first start and open in rooms. After an update from a Doma without rooms, an app from before goes on with its data, without a room and without a question | `services/permissions/tests/service.rs`, `services/room/tests` and `compositor/tests/rooms.rs`. An older and longer `vm-rooms` passed |
| On the same system, an app that opens a picture by itself has to wait. **Only this file** lets that one through, and changing it is a new question. After a no it hears "Permission denied", and nobody asks again. The no and the yes still hold after a restart. With **Yes** in all rows, the app has no room and reads the files as every app did before | `vm-rooms`, for one file and one no. It starts the permission service again in place of the computer. The rest is in `services/permissions/tests/service.rs` |
| On the same system, an app finds no files of yours with a dot in front, no other programs that run, nothing of Doma or systemd on the message bus, and no network card. An address is a question that names it, and after a no the name isn't found. A device at home, a program from outside and a link are questions of their own | `vm-rooms` for the files, the programs, the message bus and the network card. The questions are in the tests of `crates/room-net` and `services/room` |
| Three agents attacked the rooms, the files and the questions. [What they found](SECURITY.md#what-an-app-could-try) was closed, and none proved a way out of a room. A random app of 1,337 rounds found nothing more | `attacks.rs`, `tries.rs` and `sockets.rs` in the tests |
| A program that tries to get out of a real room finds nothing of the owner's: no files, other programs, message bus, network or rights | `nobody_gets_out` in `services/room` |
| Files wait for an answer, a no is an error, and links, moves and other spellings of a name open nothing | The tests of `crates/room-files`, with a real mount |
| A no survives a crash after each step on its way into the profile, a disk that takes nothing, a profile service that is gone, an older Doma in between and a visit in History. The same goes for a file that is deleted or broken on either side, and for thousands of random clicks. The two real services pass answers on to each other, to another clone and back | The tests of `services/profile-service/src/answers.rs` and `tests/answers.rs`, `crates/permissions`, `crates/history` and `services/permissions`, without a real system |
| Addresses wait for an answer, and after a no there is no connection. This computer can't be reached | The tests of `crates/room-net`, with a made-up internet |
| Programs are held, those from outside run in the room after a yes, and a link opens in another app | The tests of `services/room` |
| **File › Open** with the real xdg-desktop-portal gives the app that file, and not the one beside it | `services/room/tests/portal.rs` |
| The clipboard only after a paste or a yes, and an X server for each app | The tests of the compositor |
| The microphone is silent until there is a yes | The tests of `services/room`, with a real PipeWire |
| Firefox 162, VSCodium 1.143, GIMP 3.2 and the game SuperTux open in rooms and work | By hand |
| **Open in VM** shows an app from an AppImage or a `.deb` among the other windows, with and without the internet. Nothing of the owner is in the machine, and nothing of it stays | By hand, and `services/vm/tests/machine.rs` with the real machine |
| [Every app has properties](APP_ISOLATION.md#the-properties-of-an-app) with the path of its program, and **Open in Explorer** selects that file: for Firefox, Doma Explorer and a window that nothing in the Start menu belongs to | By hand, on a virtual screen. The tests of the taskbar and Control Panel have made-up apps of each kind, and ones that lie |
| Clocks from Flathub, from the search in Software to **Remove**, and to the newest version and back | By hand, with the real Flathub. The tests of the profile service have a stand-in for `flatpak` |
| LocalSend from a `.deb` and KeePassXC from an AppImage open in rooms | By hand. The tests of `crates/downloads` have made-up files, hostile ones too |

**`vm-rooms` passed with the finished package** on 29 December 2026. It began with the released 0.2.5 and the very programs that people have, and updated to this source while an app was open. It also forgot the answers of an app in its properties. The shorter one of today has none of that, and hasn't run yet.

**Firefox in a room with [Protected files](PROTECTED_FILES.md#apps-in-rooms) on** opened a window on a real computer on 31 December 2026, but couldn't start the processes for its tabs. The repair still needs a trial with Firefox and a run of the kernel test `a_room_can_inspect_only_its_own_starts`.

**On a real system, these haven't been tried,** only on virtual screens or in the tests of the parts: file dialogs out of a room, the camera, the microphone, the screen, apps from Flathub and from files, and **Open in VM**.

**Nobody has tried:**

- a day of work with it: how many questions come, and whether they are the right ones
- **Properties** and **Open in Explorer** for a real app from Flathub, one from a file, and Steam
- an app with many plugins, and a game that needs a fast graphics card
- the VM on a computer with an Intel processor, and beside a real graphics card
- a real `.rpm`, and a profile with an app from Flathub on a second computer
- sound, pasting, dragging and **Move to trash** with real apps in rooms. The last one probably fails
- a real camera, a real microphone, a video call, and a drive that is unplugged while an app has it open
- a printer or a television at home
- the answers in the profile on a real system: with **Get changes**, after a new installation, and from a build without them and back
- any of it on the ThinkPad

## Twelve pieces of security

[All twelve](SECURITY_OPTIONS.md) were built on 30 and 31 December 2026, for version 0.3.0. **No real computer has run any of it yet.** This is what tests, virtual screens and virtual machines have shown. **The VM tests named here passed in a longer form.** [The shorter ones](#the-vm-tests-that-have-never-run) of today haven't run yet:

| What was seen | Repeated by |
| --- | --- |
| `sudo`, `systemctl` and `run0` from a program wait for a click, and what is typed in Terminal runs at once. The 15 minutes end with the program. Many ways around it end with the window or a no, among them a click without a mouse, a terminal that the program opens itself and a program that turns into a part of Doma. Without the guard, the owner still gets root | An older `vm-guard` passed with all of it. Today `vm-guard` and `vm-guard-attacks` have what only a whole system shows. The 15 minutes and most ways around `sudo` are in `services/guard/tests` |
| A real `cargo` with a bad `build.rs` can't open the SSH key, `git push` can, and **Allow…** lets one program through. A crash and a restart keep it that way | An older `vm-protected` passed. Today's has a build script, a push, **Allow…** and a restart. The box, the Trash, changed links and folders around a protected one are in `services/guard/tests` and `crates/protected/tests/kernel` |
| One damaged file closes nothing in Doma Keys. Computers that don't know each other don't fill the repository, and all have everything once you have answered | Each file damaged in five ways, a stop at every step with one of the two copies damaged, and 200 random months of two and three computers with wrong clocks. Not on a whole system, and not with a disk that is really broken |
| Doma Keys opens with the right password, and nobody is locked out by a wrong or changed one, a service that hangs, crashes or is missing, damaged files or a full disk. The passwords that oo7 had are there afterwards, and a push asks if a program wants it | Older and longer `vm-keys`, `vm-password` and `vm-sign-in` passed, and so did `vm-unlock`. Today `vm-keys-trouble` has a service that hangs, one that is missing and files that are gone. Damaged files and a full disk are in `services/keys/tests` and the three trials in `services/keys/trial`, which pass |
| A computer with 0.2.6 installs all of this with six windows open, goes back in History, forward again, and restarts. Nothing is lost, and nobody has to sign out | `vm-real-update`, passes |
| A new installation has all of it, and Firefox finds the way to Doma Keys | `vm-install` and a longer test of Firefox passed. `vm-third-party` looks at the way to Doma Keys now |
| After an update, everything in the home folder stays. After the next restart, a planted service, a line in `~/.bashrc` and a setting of Git are gone and never ran, and a service that was allowed is there. If the look hangs, the computer starts after 20 seconds | An older `vm-starts` passed. Today's restarts twice, and lets the look hang for 4 seconds |
| The computer starts with all of it, no part has failed, and the menu before the start works with its new pictures | `vm-system` and `vm-boot-menu`, pass |
| With this kernel, on Btrfs and ext4, a protected file stays closed on every way that we could think of. It also stays closed while the guard crashes or is replaced, and a single file that is written anew is protected again | `crates/protected/tests/kernel` and `services/guard/tests/kernel.rs` in a small virtual machine, pass |
| Going to a project from an archive asks before its hook starts with Claude Code. In the same Terminal, a push with a key in it asks and stops, and a paste from the internet asks in a tab that is root. All three have the settings of the real modules | By hand, on a virtual screen, with a made-up root and a folder in place of GitHub. The case `terminal.questions` has the two about Git |
| Something that was put away, a known hole, a refused build script and keys in files speak in the same minute. One balloon follows the other, and each button does its work | The case `notifications.security` |
| The portal sees the screen and what is copied only over a connection that it has proven to be its own. A program that connects, leaves the connection to another one and turns into the portal gets nothing, and neither does a portal without a proof. A portal of this version still shares the screen with a compositor from before. **On a whole system, nobody has seen it yet** | `crates/desktop/tests/sight.rs`, the tests of the compositor and the portal, and the cases `portal.share` and `session.picture` |
| A program that had heard a no for root got a yes, under the one for everything that another program starts. [That stays open](SECURITY.md#a-yes-for-everything-it-starts) | By hand, with the real guard, real shells and a stand-in for the window |
| The first day with Doma Keys: the words of a paper, a token of Cargo, a key of AWS and a `.env` move in, no copy is left, a program gets a value after a click, and the lock closes it. The service, the guard and the windows are the real ones | The case `keys.first-day`. Moving an SSH key in at a real `sshd`, and a push with it: by hand |
| [What you have chosen in Firefox](PROFILES.md#what-you-have-chosen-in-firefox), with the real Firefox 162 in a sandbox: a used Firefox gets into both files and stays as it was. A setting, a container, a website and a bookmark that somebody has clicked are in the files. What somebody writes into the files is in Firefox at its next start, no bookmark is lost, and three more starts change nothing. Firefox was killed in the middle of an import of 4,000 bookmarks and bookmarks were turned off after that: all of them came back first. One that was deleted right after an import stayed deleted. A new Firefox gets everything from both files | By hand on 31 December 2026, with the code of the service for a single look, and with settings made through Firefox's own functions instead of a mouse. `one_look_at_a_real_firefox` in `services/profile-service/src/firefox/tests/real.rs` is the half of it that is in the repository |
| Logins, codes, passkeys and saving in the real Firefox of nixpkgs, in 41 steps, with made-up entries, also in a room. The add-on, which Mozilla hasn't signed, is there at the first start, after ten more, after a crash and after a new version, also in a private window and in a tab that comes back. With a loader that is broken on purpose, Firefox starts and saves passwords itself. An add-on of somebody else without a signature stays out. A day with 400 entries of 1Password and the real service, where only 1Password is made up, also a new account whose password Doma makes and that is on the phone 5 seconds after **Save** | `services/keys-firefox/examples/try.sh`, `room/room.sh` beside it, `ONLY=starts` for the starts, and `ONLY=app` for the day. Somebody has to start them |
| The first day of somebody with 1Password: connecting, a password that is different on the phone, the first token, the 24 words with their mark, another recovery key in Control Panel, and one paper for both again. The windows, the service, the guard and the profile service are the real ones | By hand, on a virtual screen |
| A password in `~/.netrc` is protected from the window **Keys in your files**, and stays so after an editor has written the file anew. The kernel's part is made up there | The case `loose-keys.protect` |
| `cargo update` with the real crates.io takes no version from this week, and one exception lets in one version | By hand. `services/build-server/tests/young.rs` has a made-up crates.io |
| With the real list, a copy of Doma's own `Cargo.lock` has two known holes in `zbus` 6.8.0 | By hand |
| `doma hit arrayref@0.3.10` says no on the owner's PC, after a look at about 100 projects | By hand |
| Real Claude Code starts nothing that a blocked project brings, and everything that is the owner's | By hand, in a sandbox |

**Nobody has tried** a day of work with it. What is missing for each piece is [below](#what-nobody-has-tried-on-a-real-computer).

**`vm-third-party` passed with them** on 31 December 2026, in its longer form: a file dialog, notifications and a shared window, also with the portal that has to prove itself. **The long `vm-keys-computers` passed, too,** in more than four minutes: an entry got from one computer to a new one over a real `sshd`, opened there with the 24 words, and the Git host could read nothing of it. The one of today signs in at both computers at once, opens the repository instead of pushing it, and has no restart. It hasn't run yet. `vm-commits`, `vm-switch` and `vm-story` looked for the profile at its old place. They have the right one now, and nobody has run them since.

## What works

- **The README's example.** Install an app, give it a shortcut, change the wallpaper, commit and push. A clean virtual machine made the same desktop from the commit. The app was a terminal, because Blender needs 4.8 GB.
- **A clean start at every boot,** with kept folders that survive restarts and power cuts.
- **History,** there and back while the desktop runs. A version that doesn't start gives way to the one before.
- **Getting everything back** from your private repository, in the installer or at the first sign-in: apps, settings, files, and secrets with the recovery key.
- **Installing** from an image without a network, with an encrypted disk.
- **Choosing where Doma comes from** in Doma Update: official releases, the main branch, a fork or a folder. The ThinkPad went from 0.1.0 to the main branch, with finished programs from GitHub, when the choice was still in System Properties. Doma tells an official release from a fork with the same number.
- **Several displays,** each with its own scale: `Super+P` with its list, windows and files that are dragged across, and windows on half of the screen.
- **Printing** from Notepad, Paint and Picture Viewer, on paper or into a PDF file, also with a printer that needs a driver.
- **Services, Device Manager, Event Viewer and Task Manager,** and My Computer with every disk and how full it is.
- **A photo of your own** beside your name.
- **[Limits](SECURITY.md#domas-own-apps) for archives and for six of Doma's own apps,** against tests that try to get out of them.
- **Terminal,** Doma's own. It shows `vim`, `less`, `htop`, `git`, `tmux` and `cargo` as another terminal does, and stays open with a half-written line while the desktop is replaced.
- **Third-party apps:** Firefox, GTK 4 apps and X11 apps, with file dialogs, notifications and sharing one window.

To see it, run `nix run .#vm`, or [a session without a monitor](../AGENTS.md#see-it-run).

## What nobody has tried on a real computer

All of these work with made-up devices or services.

| Part | Still open |
| --- | --- |
| [A key in a push](DESIGN.md#a-key-in-a-push) | A real push to GitHub that is stopped, by hand and by an agent, and what GitHub answers for a private repository. How often it asks for nothing in the owner's own projects |
| [Several displays](DESIGN.md#several-displays) and [windows on them](DESIGN.md#windows-on-several-displays) | Real monitors, a projector, a television or a dock, and a real graphics card that draws the same picture twice. Whether it stays smooth while a window is on both. The keys of a real keyboard: on some laptops, the one with the projector sends `Super+P` and lets go at once, and then the list may only flash |
| [A question before a risky paste](DESIGN.md#terminal) | How often it comes in a week of real work, and whether it comes for something harmless. `fish`, `zsh`, `tmux` and SSH to a real computer |
| [Halves of the screen](DESIGN.md#windows) | A real mouse or touchpad against the edge of a real monitor |
| [Printers](DESIGN.md#printers) and [the print window](DESIGN.md#the-print-window) | Paper. How Doma's font looks in print, whether margins, both sides, landscape and colors come out as the window shows them, and what a real printer says when it has no paper or is switched off |
| [What you have chosen in Firefox](PROFILES.md#what-you-have-chosen-in-firefox) | The whole way with a real Firefox, the real window that asks and a mouse. The running service has only met a made-up Firefox, and the real one was always closed when Doma looked. Nobody has tried it in a room, with the real guard, with Firefox Sync, with a real extension from addons.mozilla.org, or on two real computers |
| A printer that needs a driver | A real Brother, Samsung or Epson: whether a page comes out right, what it says about itself over USB and in the network, and how long **Install** takes |
| [Keys in your files](DESIGN.md#keys-in-your-files) | A look at a home folder that somebody has used for years: how long it takes, how many of the keys are none, and which are missing. After a move: `cargo publish`, the commands of AWS, Docker, Podman, Git and `gh`, `npm`, `twine` and `ssh`, each with a real account |
| [The same as 1Password](DOMA_KEYS.md#the-same-as-1password), through its app | All of it with the real app: whether it takes a connection that one program makes and another one uses, what it calls Doma in its question, what it says after a no and after a lock, how long a look takes with hundreds of entries, and [whether a passkey survives a new password](DOMA_KEYS.md#the-trial-with-a-login-that-nobody-needs). The window, the balloon and the list in Firefox were only tried with made-up accounts, never with a real one or a real 1Password from Software |
| The same without the app, with 1Password's own program `op` | A sign-in at a real account, above all the code that it asks for on a new computer, what a real server says to a wrong password and to too many requests, how it names who may write to a vault, and a service account. The real `op` has only talked to a server that we made up |
| [Services](DESIGN.md#services) | Stopping a service of a real Doma computer, or turning one off for good. Some may show up as added by you although NixOS brought them: then they are missing in `crates/units/services.toml` |
| [Known holes](DESIGN.md#known-holes) | The timer after a real sign-in, and how long a look through a large home folder takes on the laptop. An agent that repairs something with the copied text |
| My Computer | Its numbers on a Doma computer. They were right on a PC with an encrypted Btrfs. A real Windows partition, above all one of a Windows that was put to sleep instead of shut down, a real USB drive, and Doma that runs from one |
| [A new project](DESIGN.md#a-new-project) | Real hostile projects, and a day of work with it: how often the window comes, and whether it ever asks about a project of yours. Claude Code, npm, pnpm, Codex, opencode, mise and the rest were tried with made-up projects, Cursor and VS Code not at all. Also a sign-in with the variables for npm, and zsh and fish |
| [A photo of your own](DESIGN.md#users-and-passwords) | A photo from a phone, and the sign-in of a real computer with it |
| [A new password](DESIGN.md#users-and-passwords) | Changing it on a real computer. The real `passwd` and PAM did it in a small virtual machine |
| [The lid, the battery and the power mode](PROFILES.md#power) | An empty battery, stopping to charge at 80%, sleeping with a closed lid after its other display went, and how much *Power saver* saves |
| [Stay awake](DESIGN.md#stay-awake) | A talk with it, and **Even with the lid closed**: whether logind leaves the lid alone meanwhile, and whether the computer goes to sleep in the bag when the time is over |
| [When nobody is there](PROFILES.md#when-nobody-is-there) | How the pictures look on a real panel, how long the panel takes to come back, whether a monitor on a cable stays quiet, and sleep on battery. A real Firefox, VLC or mpv that keeps the computer awake. If the session manager itself hangs, a locked session stays covered, and only another console helps |
| [Sounds](DESIGN.md#sounds), and [loudspeakers and microphones](DESIGN.md#sounds-and-multimedia) | Whether the first sound comes right after signing in and the last one is heard to its end. A Bluetooth headset, a real microphone, and what real devices are called there |
| [Mouse Properties](DESIGN.md#mouse-properties) | How any of it feels: the speeds, the right button in the corner, and 300 milliseconds until pointing at a file selects it. The sign-in screen doesn't know these settings. The larger pointers in a real Firefox, an app made with Qt or an X11 app |
| [The keyboard](DESIGN.md#the-keyboard) | Real keys, their light and Num Lock. A system with other [formats](PROFILES.md#the-keyboard-the-language-and-the-formats) was never built. Doma's own clock and lists don't follow them |
| System Properties and Device Manager | What a real laptop says about its fingerprint reader, batteries and ports, and `Super+Pause` on a real keyboard |
| Event Viewer | Months of a real laptop, and how long a search takes there |
| Task Manager, and [an app that is stuck](DESIGN.md#when-something-is-stuck) | A real browser, whether something is taken for stuck that isn't, and what is said when the memory runs short. A small virtual machine with the real systemd slowed down a made-up app and gave it its priority back |
| Paint | A real mouse or touchpad, a real `Print`, and pasting a picture into Firefox |
| Terminal | SSH to another computer, and an input method. [The red mark](SECURITY.md#root-and-other-computers-in-terminal) with a real `sudo`, `su` and `run0`: tests have made-up facts for root, because no test may be root |
| [Was I hit?](SECURITY.md#was-i-hit) | A project with npm, pnpm or uv: their caches are known only from their documentation. A real bad crate, luckily |
| [The first start of a local build server](DESIGN.md#build-monitor) | A real download with its bar, and **Stop** in the middle of it. The real systemd. A first sign-in with a profile that has it on, before there is a network. Tests have made-up answers of Nix and systemd |
| [Security Settings](DESIGN.md#security-settings) | A real activation after a click, and that the piece is really off then |
| [Nothing starts by itself](SECURITY.md#nothing-starts-by-itself) | The first start after the update on a computer with years of files, and how long the step takes there. How often the balloon comes in a normal week with Claude Code and Codex |
| [A program that wants root](DESIGN.md#a-program-that-wants-root) | A real day with Claude Code and Codex: how often the window comes, whether it is in the way, and whether something that you do yourself is taken for a program. Your own scripts that use `sudo` ask now, too. How often *~/.bashrc has changed since you signed in* comes in a normal week, for example with rustup, direnv and Claude Code's updates of itself. An update from 0.2.6 while windows are open |
| [No package younger than 7 days](SECURITY.md#no-package-younger-than-7-days) | An installed Doma. The rule was tried with real packages, but the file `/.cargo/config.toml` was never made by a real start. Two computers with a build server between them, too |
| [Protected files](PROTECTED_FILES.md) | An older `vm-protected` passed, with the real kernel, Cargo, `git push`, the windows and a restart in one test. On a virtual screen, the real guard and the real windows worked together with a stand-in for the kernel. Small virtual machines with this kernel, the real `ssh` and the real services refused what they should. A day with a real Firefox, 1Password, Telegram and `gh`, inside and outside of their rooms. How often a program is refused that should be on the list. Whether the sign-in waits on the laptop, and how long the first look at the store of Nix takes there: 3 seconds on a fast PC |
| [`gh`, Cargo and Git over https with Doma Keys](DOMA_KEYS.md#git-gh-and-ssh) | A real token at the real GitHub, `gh auth login` in a real browser, `cargo publish` at crates.io, and a proxy of a company. `gh`, Cargo and Git themselves are the real ones in the tests |
| [SSH and Git with Doma Keys](DOMA_KEYS.md#git-gh-and-ssh) | A push to GitHub with your own key, your keys moving out of `~/.ssh`, signed commits on GitHub, and how often the window comes on a day with several agents |
| [Logins in Firefox](DOMA_KEYS.md#firefox) | The add-on in your own Firefox, and real websites: whether the list opens at their fields and fills them in, and whether the balloon comes after a sign-in, and not after a wrong password |
| [Doma Keys at the sign-in](DOMA_KEYS.md#sign-in-lock-sign-out) | A real laptop: the time that the sign-in takes, sleep with the lid closed, two accounts, and the update of a computer with passwords from years. Whether Chromium, Signal and Mail find theirs again |
| [Doma Keys on two computers](DOMA_KEYS.md#the-24-words) | Two real ones with the real GitHub, a new computer from the real image with the 24 words, and a lost one |
| [Passkeys](DOMA_KEYS.md#passkeys) | Any real website |
| [Limits of Doma's own apps](SECURITY.md#domas-own-apps) | The six apps on a real computer. On a virtual screen, the finished programs opened, saved and printed. Moving a picture into the Trash from Picture Viewer, and an archive on a USB drive |

## The VM tests that have never run

The VM tests were made anew on 31 December 2026, so that each but `vm-install` takes [less than a minute](TESTING.md#tests-in-virtual-machines). **All of them have run for 0.3.0 since, on different states of that day,** and each has passed at least once, but for `vm-rooms`: it was refused by Protected files at first, and then ran out of time on a busy PC. The owner chose to release after sign-in, installer, Doma Keys, protected files and root had passed on the final version. All tests together, and the full suite, run after the release, and what they find goes into 0.3.1. Whoever moves or renames a window, an ID in it, a unit or a file looks for it in `crates/machines` and `nix/tests`, too, because nothing else notices a wrong name there.

## The checks

`nix run .#check` runs them all: format, clippy, more than 5,000 tests, the NixOS modules and the tests in virtual machines. On a computer without Nix, it is `tests/nix.sh run .#check`. A complete run takes about an hour and a half on the owner's PC. The 195 cases on virtual screens are extra, with `doma test`.

**Every test in a virtual machine is shorter since 31 December 2026,** and [the shorter ones ran for 0.3.0](#the-vm-tests-that-have-never-run). What is written here as seen was seen in the longer ones.

Two tests of the compositor fail now and then, and nobody has found out why: `x11_apps_stay_open_when_the_desktop_is_replaced` and `firefox_opens_a_page_and_takes_text`.

## The acceptance tests

**Passes** means that everything in the [test](TESTING.md#acceptance-tests) was seen working, in a VM or on a virtual screen. The last column names the check that repeats it. Where there is none, somebody did it once by hand. All but 3, 31, 32 and 33 are from before [apps left the system](#apps-without-a-build).

| Test | Result | What was seen, and what wasn't | Repeated by |
| --- | --- | --- | --- |
| 1. Two agents, one owner | In part | Two tasks saw only their own screens, and taking over stopped the agent at once. A virtual screen played the owner. Nobody checked the pointer and clipboard of a person at work | |
| 2. Kept and temporary | Passes | In a longer test, with folders inside of kept ones, a wrong clock and a full disk. The shorter one hasn't run yet | `vm-kept`, and the tests of `doma-folder-helper` |
| 3. Rebuild from Git | Passes | With a terminal in place of Blender | `vm-story`, from a commit that is there already |
| 4. One shared window | Passes | With a small app for calls, made for the test. It also ends when the window closes or the screen locks. Firefox passed it on 25 December, and nothing repeats that any more, because it takes a page with JavaScript | `vm-third-party`, where the owner stops it. The rest is in `services/portal/tests/service.rs` |
| 5. One profile, two sources | Passes | The tests of `crates/snapshot` | |
| 6. Someone else's failure | Passes | | |
| 7. A branch that moved | Passes | On a virtual screen, where a stand-in switches the system | |
| 8. Install offline | Passes | In a longer test, which also tried Doma without installing it. The shorter one hasn't run yet | `vm-install` |
| 9. Install lightweight | Passes | Not repeated since the last fixes to the installer | |
| 10. Late results | Passes | The older build was cancelled. That one finishes last happened only in a test of `crates/dev` | |
| 11. Edit after passing | Passes | | |
| 12. Fine alone, broken together | Passes | | |
| 13. Only a color | In part | The color showed after 2.5 seconds, without compiling. For the schema, only the list of tests to run was checked | |
| 14. Bad update | Passes | In a longer test, through all three attempts. The shorter one begins with the last attempt, and hasn't run yet | `vm-bad-update`. When a version gives way and when it stays: `boot_failed.rs` of `doma-fakes`. What the profile holds then: `arrive.rs` of `doma-profile-service` |
| 15. Back past a kept folder | Passes | In a longer test. The shorter one hasn't run yet | `vm-bad-update` |
| 16. Power cut | Passes | On a whole system at every step, until 31 December 2026. The shorter tests of today cut the power once each, at the worst step, and haven't run yet | `vm-power-cut`, `vm-root-reset`. At every step without a virtual machine: `crash.rs` of `doma-folder-helper` and `root_reset.rs` of `doma-fakes` |
| 17. A display you can't see | In part | On a whole system, a layout that nobody confirmed went back. One without any display goes back in a test without a real display | `compositor/tests/trial.rs`, and with a real driver `drm.rs` beside it |
| 19. Hostile repository | Passes | In the tests of the profile service. Nobody has looked at it on a screen since sharing went | |
| 20. Secrets on a new computer | In part | With the key, secrets open. Without it, Doma works and they stay locked. Nobody looked at how it asks for a sign-in | |
| 21. Locked stays locked | Passes | | `vm-replace` |
| 22. There and back | Passes | In a longer test of its own, with a kept folder that was there all the time. The shorter one gets to the first version in the menu before the start, and hasn't run yet | `vm-commits`, and the tests of `doma-profile-service` |
| 23. A new desktop under open windows | Passes | From the release 0.2.6, with the programs that people have, to the present source, back in History and forward again, and then a restart: Explorer, Notepad, Terminal with a running program, Paint, Foot and an X11 app stayed, one of them minimized, one maximized and one on half of the display. While locked, only between two copies of the same programs. The shorter test begins with the last release, has four windows and no restart, and goes to a finished system. It hasn't run yet | `vm-real-update`, `vm-replace` |
| 24. Nothing at rest | Passes | No frame and no wakeup in a minute with four windows, at 1440 × 900 and 5120 × 2160. The clock's change of minute wasn't seen | `doma test --case session.at-rest` |
| 25. Smooth while building | In part | Software, beside a build with Cargo and not an app that Nix installs. The compositor stayed within the budget in every frame: at most 3.9 ms of 4.1. In the slowest 1% of the frames, it and the app together took about 4.6 ms | |
| 26. No creep | In part | A thousand rounds for each of ten windows. Memory, threads and files of the apps ended where they began. The compositor grew by about 4 MiB in 5,000 rounds, probably from fragmented memory. Welcome, the greeter, the lock screen and the prompt weren't part of it | |
| 28. Everything comes back | In part | `crates/installer/tests/moving.rs` does it on files instead of disks. Nobody has repeated it on a whole system | |
| 29. A new installation takes the place of the computer in the setup | In part | With the real programs, on files instead of disks | The tests `restoring` of `doma-profile-service` and `moving` of `doma-installer` |
| 30. Files that follow you | In part | The same | The same |
| 31. An app at once, or not at all | In part | It opens without a build, a new installation got the same set, and power cuts at any moment took nothing away. It takes longer than it should | `vm-switch`, `vm-apps`, and `vm-story` for a new installation |
| 32. Each commit starts | Passes | In a virtual machine only, in a longer test. The shorter one hasn't run yet | `vm-commits`, and `arrive.rs` of `doma-profile-service` |
| 33. Apps that ask | Passes | In a virtual machine only, with the finished package | `vm-rooms`, in part. The rest is in the tests of `services/room` and `services/permissions` |

## The milestones

| [Milestone](ROADMAP.md#the-milestones) | State |
| --- | --- |
| M0: Design and foundations | Done |
| M1: One window | Done |
| M2: One regression | Works. Test 13 is open in part |
| M3: Two agents | Works. Test 1 needs a person at a real desktop |
| M4: First boot | Done, in a VM |
| M5: Clicks become a commit | Works in a VM. Tests 13, 25 and 26 are open in part |
| M6: Sharing | Built, and taken out again on 28 December 2026 |
| M7: Real hardware | One laptop uses Doma. Docks, Bluetooth and the battery are open, and so is the PC |
| M8: New laptop, same desktop | Works in a VM. Tests 20 and 28 are open in part |
| M9: One click to Doma | The first release is out. The way from another Linux is gone, after the app for it had failed on several PCs. Nobody has started Doma from a real USB drive, and the demo isn't started |
| M10: Loose ends | Begun. The hours of the night light are in Control Panel, and what happens when nobody is there works on virtual screens |
| M11: Apps without a build | Out since version 0.2.4, and [tried in virtual machines](#apps-without-a-build). Tests 31 and 32 are open in part |
| M12: One system for everybody | Not started |
| M13: Apps that ask | Built, and [not seen by the owner yet](#apps-that-ask) |
| M14: Your keys and root | Built, and [not on a real computer yet](#twelve-pieces-of-security) |

The first measurements, with a release build on a virtual screen of 5120 × 2160: all of Doma's programs together keep 11 MiB after sign-in and 24 MiB with four windows, and the compositor 4.5 MiB. The [budgets](PERFORMANCE.md#budgets) are 200 and 50.

## What is missing

- **A real Git host.** Pushing and getting changes used local servers without a sign-in. Installing an update was only tried with a made-up internet, although with the real programs of 0.2.1. Nothing repeats that on a whole computer any more.
- **[The speed of an app right after a start](#apps-without-a-build),** and the rest of the tests for the app layer.
- **Showing an agent one of your live windows.** An agent in its sandbox can't ask for one, so the time limit that [Security](SECURITY.md#showing-an-agent-one-live-window) promises isn't there either.
- **A VM that shows no window.** That was so in 2 of about 130 starts, on a busy disk, and nobody knows why.
- **A newer key of Flathub.** The one in Doma ends on 14 June 2027. A Doma from before then can't get anything from Flathub afterwards, so a release has to bring the next one in time.
- **A check that a new Firefox still loads the add-on of Doma Keys.** Mozilla hasn't signed it, so [Doma has Firefox load it at each start](DOMA_KEYS.md#without-a-signature), and a new Firefox can end that. Somebody has to start the trial for it. Firefox saves passwords itself then, and the window says that the add-on isn't there.
- **What we know about Doma Keys and haven't repaired** is under [Known gaps](DOMA_KEYS.md#known-gaps).
- **The newest `zbus`.** With the one in Doma, a program that already runs on your computer can cut a service of Doma off from D-Bus with a single message (RUSTSEC-2026-0724 and -0740). It can't read or change anything that way. The repaired version is from 29 December 2026 and has much new code, so Doma waits until 5 January 2027, in case something is wrong with it.
- **Reading the controls of third-party apps.**
- **Some printers.** Doma has four drivers. A printer that needs another one says so in **Add Printer**.
- **Page Setup, and Doma's print window for Firefox** and other third-party apps. They have their own.
- **Starting without a password,** and *Do not disturb*.
- **Checking other people's versions of apps.** Doma can't tell whether that version of nixpkgs comes from NixOS, and the review says so.
- **After Doma's desktop was replaced,** the middle-click selection comes back only once its app has the keyboard again.
- **Computers with ARM processors** were never built for. Images start only with UEFI.

### Found while the app layer was tested

None of these is dangerous. They are still open in version 0.3.0:

- **An old set of apps stays on the disk too long.** At its end, an older `vm-apps` took the apps out that nobody needed any more, and one set was still there after two minutes. It costs only space, and nothing looks at it any more.
- **A service that is turned on right after the start can be taken back,** if the network has no address yet: `NetworkManager-wait-online.service` fails, and with it the switch. Trying again later works.
- **Return uses the number that the system had.** After about 20 switches during visits, it could be missing in the menu before the start, because NixOS keeps only the newest 20.
- **These tests of whole systems have never run with the app layer:** `vm-replace` and `vm-power-cut`. All VM tests run before version 0.3.0, once the owner says to release it.

### Found while 0.2.3 was tested

None of these stops anybody, and none loses data by itself. They come next:

- **A new password and a power cut.** The passwords of apps change to the new one about a second before the disk has it. If the power fails in that second, the old one signs in, and the passwords of apps open with the new one. The disk has to come first.
- **The black moment** between "Starting Doma" and "Unlock the disk". Nobody has measured yet where it comes from.
- **Change Password** once opened without a field that has the keyboard, after the screen had been unlocked. A click into the field helps.
- **A letter can repeat** if the computer is so busy that it notices late that the key is up. That was only seen in overloaded machines of the tests.
- **Keep after restart** can take long while something large is copied, because it waits until the whole drive has written everything.
- **The windows Open and Save** can be put onto half of the screen, like a window of their own.

## What only the owner can check

On the [PC and the ThinkPad](DECISIONS.md#the-first-computers). The installer erases the disk it is given, so back up first.

1. Write an image to a real USB drive, start from it and choose **Try Doma**. The disk isn't touched.
2. Graphics: both displays at their full size and rate, scaling, unplugging and plugging in, and OpenGL apps.
3. Docking and the battery. Sleep over hours.
4. Bluetooth, sound and removable drives.
5. Install, restart without the drive, and use it for a day. In a VM, the boot menu took about 25 seconds to appear, and nobody knows why.
6. Speed: frame times, input delay and power. A virtual screen can't show them.
7. Test 1: work on the desktop while two agents run.
8. Push to your own Git host, and install a computer from it.
9. The [menu before the start](ARCHITECTURE.md#how-a-computer-starts) on real firmware. Only a virtual machine has shown it, with every kind of trouble. That test took 13 minutes, and the ones of today haven't run yet: `vm-boot-menu`, `vm-boot-fallback` and `vm-boot-hang`. Look whether the picture fills the panel, whether `Space` opens it, and whether **Linux Boot Manager** is still in the `F12` menu. Then commit an app and a wallpaper as two versions and choose the first one: after signing in, it is there with its own wallpaper, and **Return** leads back.
10. Install a large app, such as Blender, and take the time until it opens. Then install Steam, which needs a build.

## What the owner has to decide

- Is the rest of what the agent [decided about app isolation](DECISIONS.md#app-isolation) right, and are the [windows without an approved picture](APP_ISOLATION.md#windows-without-an-approved-picture)?
- After how long does an agent stop seeing a window that you share with it?
- Are these words right: "Doma couldn't check whether this is an official release"? Such builds come first in a review and aren't blocked.
- The approved design doesn't show every window and icon. The others follow its rules, such as the installer, the welcome window and icons for devices. Are they right?
- Are [the words that came with the app layer](DESIGN.md#words-on-screen) right? One sentence is new, and it says before **Install** that an app needs a build.
- [What these docs filled in](DECISIONS.md#filled-in-by-these-docs) still needs a look.
