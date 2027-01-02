# Architecture

Doma OS is one system: [NixOS](https://nixos.org/) underneath, a desktop environment of its own on top, and one TOML [profile](PROFILES.md) that describes both. Every piece can rely on the others, because no other desktop or distribution is supported.

This page covers the pieces, what happens when you change a setting, and what must hold when something fails.

## The pieces

```mermaid
flowchart TB
    subgraph session["Your session"]
        apps["Core apps"]
        tray["Taskbar"]
        cli["doma command"]
        comp["Compositor"]
    end
    service["Profile service"]
    repo[("Profile repository")]
    helper["Activation helper"]
    system["System generations"]
    sets["App sets"]


    apps --> service
    tray --> service
    cli --> service
    service <--> repo
    service -->|"settings that need no build"| comp
    service -->|"approved snapshot"| helper
    helper --> system
    service -->|"apps"| sets
```

| Piece | Runs as | Job |
| --- | --- | --- |
| Compositor | You | Windows and their frames, input and displays. On Wayland, this is also the window manager. The same program runs on hardware, headless, or in a window of another desktop during development |
| Session manager | You | Starts the parts of your session, restarts one that stops, and owns the sockets that apps connect to |
| App proxy | You | Keeps third-party apps connected while the compositor is replaced |
| Room (`doma-room`) | You | Runs an app from outside Doma [in a room of its own](#third-party-apps), and holds what the app wants until you have answered. There is one for each such app |
| Permission service | You | Keeps what each app may do, and has `doma-ask` ask you. It is the only code that writes the answers that count, and runs only while an app in a room does. The profile service [brings the lasting ones into the profile](APP_ISOLATION_DESIGN.md#the-answers-and-the-questions) |
| Small VM (`doma-vm`) | You | Runs a downloaded app [in a virtual machine](APP_ISOLATION_DESIGN.md#the-vm) and ends with it. Only after **Open in VM**, which [nothing opens at the moment](APP_ISOLATION.md#open-in-vm) |
| Greeter | Its own system user | Signs you in, before any session exists |
| Lock screen | You | Covers the session until you sign in again |
| Taskbar, Search, notifications and core apps | You | The interface. They ask the profile service for changes and never run Nix themselves |
| Profile service | You | The only code that writes a profile. It checks every change, whether it comes from the GUI or the `doma` command. It also gets [your apps](#the-app-layer) |
| Confirmation prompt | You | Asks for your click when a program from outside Doma wants to change the system. There is [no password to type](SECURITY.md#no-passwords-after-sign-in) |
| Watcher | You | Notices [apps that are stuck](DESIGN.md#when-something-is-stuck), and lets everything else go first. Lets apps that you can see [go before the others](#who-goes-first). Sleeps until the kernel or the compositor has something to say |
| [Build server](#rust-builds) | You | Runs local Rust builds and, if you allow incoming connections, builds from paired computers |
| Activation helper | Root | Switches to a system you approved |
| Folder helper | Root | Moves and mounts kept folders. Checks every path, because the list comes from a file you can edit |
| Radio keeper | Root | Remembers which radios are off, whoever has turned them off, and turns them off again at the next start |
| Start words | Root | Says while the computer starts what everything waits for, if that takes long |
| Look at what starts by itself (`doma-starts`) | Root | Puts away [what nobody has declared](SECURITY.md#nothing-starts-by-itself), at the start of the computer and before the sign-in |
| Guard | Root | Decides [who else becomes root](SECURITY.md#becoming-root) and has a window ask you, whose program is a user of its own. Gives the kernel the list of your [protected files](PROTECTED_FILES.md) |
| Doma Keys (`doma-keys-service`) | Its own system user | Keeps [everything secret](DOMA_KEYS.md), and is the only one that opens an entry. [Its other parts](DOMA_KEYS.md#the-parts) are small programs with one job each |
| Login service, which is [greetd](https://sr.ht/~kennylevinsen/greetd/) | Root | Checks a sign-in from the greeter and starts your session |

Seven pieces run as root. Each has one job and no window of its own.

Doma has its own compositor, session manager, greeter, lock screen, taskbar, notifications and core apps, all written in Rust. The compositor is built on [Smithay](https://github.com/Smithay/smithay), and the interface is drawn with [a toolkit of Doma's own](#the-toolkit).

Underneath, Doma puts an interface on services NixOS already has: NetworkManager for Wi-Fi, BlueZ for Bluetooth, PipeWire for sound, logind for sessions and sleep, polkit for authorization, and tailscaled for the private network of Tailscale. The pieces talk to each other over D-Bus. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

### Groups of apps

The session manager puts each app that isn't Doma's own into a group of its own, with everything that it starts: a scope of systemd's user manager, `app-doma-firefox-4123.scope`. So running out of memory ends that app and not the session, the portals know which app is asking, and the watcher can lower all of an app at once. The group is made right after the app has started, and takes in what the app has started until then. A program that makes a group for itself, as browsers do, keeps it. For an app in a [room](APP_ISOLATION_DESIGN.md#the-room), the group holds the whole room, with the small programs of Doma that belong to it.

**What runs in a tab of Terminal has a group of its own, too,** `doma-tab-4711.scope` with the number of its shell. Terminal asks the session manager for it. Nothing ends with that group: closing a tab ends what it always did, and `tmux` or a program with `nohup` goes on. It also goes on after you have signed out. systemd's user manager would end then, and every group of its own with it. So the session manager leaves a small program behind that stays in the session and sleeps until the last of them has ended.

The groups belong to the user manager and not to the session manager. So an app stays when Doma is replaced while it runs. Doma's own apps, except Terminal, stay in the group of the session with the desktop. They have a worse rank than its parts when memory runs out. **Task Manager tells by the group and this rank what somebody has opened,** and not by names. What it can't tell belongs to the system.

### Who goes first

As long as there is enough for all, none of this does anything. When there isn't, for example during a build, the kernel follows this order:

| What runs short | Who goes first | Who sets it |
| --- | --- | --- |
| Processors | The compositor's thread for input and pictures, before every ordinary program. Then the group of the desktop, with ten times the weight of all apps together. Nix comes last | The compositor, the session manager, `nix/modules/nix.nix` |
| Processors, among apps | The app in front (weight 1001), then every other one that you can see (801), then the tab of Terminal that shows (301), then the rest (100) | The watcher |
| Memory | 300 MB stay with the desktop, and with up to 4 GB of memory a 25th of it. As long as the desktop doesn't need them, others have them. The sound is never compressed | The session manager, `nix/modules/first.nix` |
| Memory that has run out | What Nix builds ends first, then what runs in Terminal, then apps, then Doma's own apps. The parts of the desktop come last. Of an app, only the program that the kernel picks ends, such as one page of a browser | Whoever starts them |

**What you can see** comes from the compositor. A window is hidden if it is minimized, if others cover all of it, behind the lock screen, and while the displays are off. An app that is hidden and has a program for sound that has to be on time counts as seen, so a call or music goes on. The compositor sends the list only if it is different, and the watcher waits 150 ms for more before it asks systemd, so going through windows with `Alt+Tab` is one change.

- **Weights that somebody has set stay.** Doma's numbers are odd on purpose, because nobody else chooses them. So the watcher knows what is its own, also after one before it was cut off, and touches nothing else.
- **What is stuck still goes last,** also in front. Once it answers, it has its place in the order again.
- **Older apps** are behind one program that shows all their windows. The watcher finds them by their names, and one whose name doesn't fit stays with the rest.
- **What runs in Terminal never goes before a window,** because it is usually the build that everything else has to be protected from.

**The compositor's thread** has the lowest of the kernel's real-time priorities, below that of sound. Only a session from the greeter may have it, and the session manager keeps the right from every program but the compositor. What the compositor starts doesn't inherit it. If the thread runs for 0.2 seconds without a pause, it is an ordinary one at once, and the journal says so. When it has finished it gets its priority back, twice at most. It doesn't come from `rtkit`, because then the kernel would end the whole desktop after such a stretch. Without the right, everything works as before.

## The toolkit

Every app, the taskbar, the greeter and the lock screen are drawn with the same toolkit. It grows with them. [Milestone 1](ROADMAP.md#m1-one-window) needs a window, text, a list and a menu, and nothing more.

Six things have to be right from the first control, because they are hard to add later:

- **Every control says what it is.** Tests and agents can read its ID, role, name and state.
- **The look is data.** A new color or font shows up without compiling anything.
- **Pictures repeat.** With the same fonts, locale, clock, seed and scale, a window on a virtual screen looks the same every time. Tests compare them.
- **Slow work never blocks a window.** Anything that waits for a disk, a build or the network runs beside the interface.
- **Nothing changed, nothing drawn.** A control redraws only itself, and only when it looks different. The [performance budgets](PERFORMANCE.md#budgets) depend on it.
- **State can be saved.** An app can stop, start again in another version and show the same windows.

Text, layout, drawing and the Wayland protocol come from [existing Rust libraries](DECISIONS.md#what-the-toolkit-is-built-from). Doma writes the controls and the look.

## Pictures

Everything that shows a picture from a file asks [`crates/pictures`](../crates/pictures). It starts [`doma-picture-reader`](../services/picture-reader), a new process for each picture, which [has no rights](SECURITY.md#pictures-from-strangers). The pixels come back in memory that both share, so that nothing is copied, and what decoding took goes back to the system with the process.

- **Small pictures are made from as little as possible.** Cameras and phones put a small one into each photo. If that is too small, a JPEG is decoded at an eighth, a quarter or half of its size. Only what shows is read, and nothing is kept on the disk ([why](DECISIONS.md#pictures)).
- **Large pictures begin at a part of their size.** Picture Viewer reads up to 12 million pixels first, and more once somebody looks closer. The next picture is read ahead of time.
- **The formats** come from Rust libraries: [`image`](https://github.com/image-rs/image) for most, [`resvg`](https://github.com/linebender/resvg) for SVG, [`jxl-oxide`](https://github.com/tirr-c/jxl-oxide) for JPEG XL, [`rav1d`](https://github.com/memorysafety/rav1d) for AVIF and [`heifer`](https://github.com/HarpeLm/Heifer) for HEIC. Every picture ends up upright, in sRGB and with eight bits.
- **HEIC can be left out.** `doma.heic = false;` in Nix code of your own builds the reader without it.

## Third-party apps

**Each third-party app runs in a room of its own.** It has its own home folder, sees only what it needs of the system, and asks for your files, the internet and other programs. [App isolation](APP_ISOLATION.md) says what you see of that and [which apps have no room](APP_ISOLATION.md#which-apps-are-isolated), and [App isolation inside](APP_ISOLATION_DESIGN.md) how it works.

Third-party apps run through Wayland and XWayland. Browsers, editors and chat apps expect a few things from any desktop, and Doma provides them. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

| An app expects | Doma provides |
| --- | --- |
| File dialogs, screen sharing | A backend for [xdg-desktop-portal](https://flatpak.github.io/xdg-desktop-portal/). It also tells apps that the desktop is light, which font it has, and which pointers and how large they are. Older apps read the same from the settings of GTK and fontconfig. The insides of web pages keep their fonts |
| An X server, for older apps | [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite), which needs only basic Wayland support from the compositor. Apps without a room share one, and each app in a room has its own |
| Notifications | Doma's balloons, through the [standard interface](https://specifications.freedesktop.org/notification-spec/latest/) |
| A way to keep the computer awake | Four of them, see [When nobody is there](#when-nobody-is-there) |
| A tray icon | A place in the tray, through [StatusNotifierItem](https://www.freedesktop.org/wiki/Specifications/StatusNotifierItem/) |
| Somewhere to store passwords | A [Secret Service](https://specifications.freedesktop.org/secret-service/latest/), which [Doma Keys](DOMA_KEYS.md#sign-in-lock-sign-out) answers. An app gets what it has saved itself, and another one asks you. An app in a room can't reach it. It gets one key from the portal, with which it seals its passwords in its own folder. Apps made for Flatpak know that way. Chromium 159 fetches the key and doesn't seal its cookies with it yet, and apps that only know libsecret don't ask for it. Both keep their passwords as before, in their own folder. Apps in Electron, such as Signal, know only the names of other desktops, so outside of a room Doma starts them with `--password-store=gnome-libsecret`. In a terminal you add that yourself. Without it, Signal says that its keyring is another one, and loses nothing |
| An input method, for languages such as Japanese | The Wayland protocols that existing input methods use |

**1Password copies through a second Wayland connection.** Doma recognizes the executable beside the system package’s launcher and checks that the connection and the window with the keyboard belong to the same running process. For an app behind the proxy, only a proxy started by the session manager from an installed system can vouch for that process. An older proxy can still vouch for windows it kept open across an update. An X11 window or a helper in another process does not qualify.

Before clearing a password, 1Password checks what it copied. Its helper can ask only its own current source for those bytes, through a pipe. It learns nothing about other copies. A replacement invalidates the check and any outstanding request to clear, even when the new text is identical. Ordinary paste still goes through the window with the keyboard.

**Firefox looks like Doma,** with nothing but what Firefox has for that: a policy that sets preferences and shows the menu bar, and two style sheets, for its window and for its own pages. `nix/firefox` makes them. Whenever Firefox makes a profile, `doma-firefox-look` puts links to the sheets into the folder `chrome` in it. Firefox itself isn't changed, so any version of it works. A part that a newer version calls something else looks like Mozilla's again. `vm-third-party` only looks at the address field, so somebody has to look at the rest after an update.

Doma's look stays when you choose a theme in Firefox or sign in and get one from Sync. Firefox keeps your choice and syncs it as usual. The sheets give the window and Firefox's own pages their colors, edges, icons and heights whatever the theme. They leave web pages and warnings about dangerous sites alone.

Your own `userChrome.css` or `userContent.css` in the folder `chrome` goes first. To see your Firefox theme, replace both links with empty files and restart Firefox. To keep Doma's look on Firefox's own pages, replace only `userChrome.css`. If you just delete a link, it comes back. Preferences in Firefox and `programs.firefox` in your Nix code still go first. Doma's defaults include the scroll bars of Windows 2000, the color of what is selected or ticked, Firefox's compact size, the menu bar and Doma's title bar.

The policy also skips the pages that Firefox shows at its first start, which ask to make it the default, to choose a theme and to add extensions. They are in the settings, and so is taking over the data of another browser, under **Account and sync** and in the menu **File**. What Firefox has to say about privacy and the data it sends still appears.

Nothing in Firefox is an advertisement at first: no sponsored shortcuts, stories or suggestions, no shortcuts to shops in a new profile, no news, no recommended extensions, and none of Mozilla's other products in its settings or in a private window. These are first values and not locked. **Settings**, **Home** and **Search** turn most of them on again, and they stay on.

**The programs of your apps are in `/etc/profiles/per-user/<name>/bin`.** Up to version 0.2.3 they were in `/run/current-system/sw/bin`, where only those of the system are now, and those of [apps that need a part of it](#apps-that-need-a-part-of-the-system), such as Steam. Your session finds them by their names, and so does `sudo vim`. What has the whole path in it needs the new one, such as a shortcut or a unit of your own. A shell of root, as after `sudo -i`, only looks in the system and needs the whole path, too.

Apps made for one particular desktop, such as GNOME's or KDE's own, get no special support. If they run, good.

Other panels, launchers and lock screens can't plug in. Doma's own parts talk to the compositor through a private interface, which can change whenever both sides do.

## When nobody is there

The compositor has the clock, because every movement and every key goes through it. There is one timer, set for whatever comes next, and none if nothing does. The session manager tells it the times [from the profile](PROFILES.md#when-nobody-is-there), again whenever the plug goes in or out.

| Moment | What happens | What the next movement or key does |
| --- | --- | --- |
| The picture | The compositor covers the session, and the lock screen's program draws the picture | Brings the session back, without a password. After a key, what is typed in one go goes nowhere: whoever does that may be typing a password without looking |
| The password | The session locks, as with `Super+L`. The picture stays | Brings the dialog for the password. A letter is typed into it at once |
| Nobody uses the dialog for the password for 30 seconds | The picture is in front of it again, and what was typed is forgotten. Also without a picture. It also is there when somebody has just locked the session, and it isn't after sleep | The same |
| The displays go off | They get no signal any more, and nothing is drawn. One that is plugged in now stays off, too | Switches them on, and nothing else |
| Sleep | The session manager asks logind | Wakes the computer, which is locked. Only if the owner has turned the password off, the session is there at once |

**No app gets the key that takes the picture away.** If that was `Alt`, `Super` or another key to hold, whoever has the keyboard afterwards still hears when it is let go. Otherwise the next letters would be commands there.

**There is one drawing.** `apps/lock/src/scene` makes the pictures for the lock screen and for the small monitor in Display Properties, and the photos of both come from `apps/lock/src/photos.rs`. **Preview** is the same picture on the real displays, without a lock: Control Panel asks the session manager, and that asks the compositor.

**Nothing waits for the picture.** The lock screen's program makes it on a thread of its own, once a minute, and only the part with your houses again for each letter. Until it is there, or if it can't be made, the display is plain blue with the time, and the dialog works all the same. Should a picture end the program twice in a row, the next one goes without. Nothing is drawn while the displays are off. A whole picture takes about 50 ms at 1920 × 1080 and 300 ms at 5120 × 2160 on a fast PC, and that of the village up to twice as long. The part for a letter takes 7 to 40 ms.

**Sleep can fail,** because a driver refuses or another program is in the way. Then the session stays locked and the displays stay off. It is tried again when nobody has been there for twice as long, up to four times: after 30, 60, 120 and 240 minutes, for example. After that the computer stays awake until somebody comes.

**Locking comes first, and drawing second.** The compositor locks by itself, before anything is drawn and before another program hears of it. So the lock screen can be late or crash, and the session is covered all the same. Before it takes a movement for a reason to open the session, it looks at the clock, so nobody gets in because a timer was late. What is typed while the lock screen is on its way waits for it, and reaches nothing else.

What keeps the computer awake:

| Who | How it says so | What waits |
| --- | --- | --- |
| Firefox, Chromium and mpv with a video, Picture Viewer with a slide show | `zwp_idle_inhibit_manager_v1`, or `org.freedesktop.ScreenSaver` on the session bus | Everything |
| VLC, games | `org.freedesktop.ScreenSaver` | Everything |
| Somebody who shares a window or a display | The compositor knows | Everything |
| [Stay awake](DESIGN.md#stay-awake), for a time or until somebody turns it off | `StayAwake` of the session manager, which ends it | Everything, and with `StayAwakeWithClosedLid` also the lid |
| Chromium with music or a download | `org.freedesktop.PowerManagement` on the session bus | Sleep |
| Explorer with a copy, a move or an archive that takes more than ten seconds, and the installer | The same, with `crates/platform/src/awake.rs`. A copy that waits for an answer keeps nobody awake | Sleep |
| The activation helper, while it prepares another version or switches to it: an update, an app that is installed | logind, `idle` as a `block`. So whoever closes the lid or chooses **Sleep** still gets it | Sleep |
| Apps in a sandbox | The portal `org.freedesktop.portal.Inhibit` | Everything or sleep, as they ask |
| `systemd-inhibit`, and services of the system | logind, `sleep` or `idle` as a `block` | Sleep |
| Another session that is in front, such as a console after `Ctrl+Alt+F3` | The compositor knows. Nobody here sees what is typed there | Sleep |
| Any app that plays something that can be heard | PipeWire. It is asked when it is time to sleep, and not before | Sleep |

A program that ends holds nothing up any more. And **once the session is covered, nothing can put off the password:** a video that begins behind the picture only keeps the computer from sleeping. A command in Terminal can't keep the session open either, because `systemd-inhibit` only counts for sleep.

On a virtual screen the clock stands still, so an agent isn't locked out while it thinks. `doma screen leave-alone NAME 5` lets minutes pass. At the sign-in and in a window of another desktop, nothing happens by itself.

### The lid, the battery and the speed

The session manager decides, and every decision is in `services/session-manager/src/power.rs`. It hears from others when something is new, and never looks by itself. Its only timers are the minute in which somebody can answer, and the end of Stay awake.

| What | Who knows it | Who does it |
| --- | --- | --- |
| How full the batteries are, and the plug | UPower | |
| The lid, and whether there is another display | The compositor | Sleep: logind. Anything else: the session |
| The power button and the key with the moon | The compositor, as keys | The same |
| When charging stops | UPower | UPower, for all batteries. It remembers it in `/var/lib/upower`, which is kept |
| How fast the computer is | power-profiles-daemon | power-profiles-daemon |
| How bright the display is | The kernel | logind |

**A closed lid always leads to something safe.** logind puts the computer to sleep by itself, as on any NixOS. The session only holds it back while the owner has chosen something else, in Power Options or with [Even with the lid closed](DESIGN.md#stay-awake), and only if the compositor says how the lid is. So at the sign-in, on a text console, with an older compositor, and if the session manager has crashed, the computer sleeps. The same when Stay awake is over while the lid is closed: logind looks at the lid again as soon as nobody holds it back. The key with the moon works the same way. The power button is always held, and [turns the computer off](DESIGN.md#the-power-button) where nobody can ask.

**A UPS** can take the place of a battery in the summary from UPower. During a power cut the session keeps the same power mode and times on a desktop, and warns when the UPS runs low. Power Options shows the UPS on its own tab. Only batteries of the computer itself count for the battery sign in the tray.

**When the battery is nearly empty,** the session manager waits a minute and then doesn't ask other programs whether they mind. Whoever has chosen **Stay on** isn't asked again until the computer was plugged in. At 2%, UPower turns the computer off, whatever anybody has chosen. It waits 20 seconds with that, and as soon as it says that it has come so far, the session says so in place of any other message, also to somebody who has chosen **Stay on**.

**A laptop remembers where charging stops,** also if Windows or another Linux has set that. UPower only knows of its own limit and says that there is none. So the session manager asks it once in each session to take away any limit, unless the owner wants one.

**The display gets its brightness back** when the session ends, too. Otherwise the computer would remember the darker one for its next start.

### Displays that come and go

The compositor keeps every window's place on its display, also while that display isn't there. The window is moved into sight meanwhile, and goes back when the display does, whether the session is locked or not. The displays have an order, the one in which they came for the first time in the session, and the panel of a laptop is the first. So a panel that comes back when the lid opens is the first again. The icons stay on the first display. One taskbar process keeps a bar on each display. Its menus open on the bar that was clicked. The compositor sends keys to the lock surface on Main even if the pointer is on another display. A part of the desktop whose display goes is told to close, and its program makes a new one. A display that comes while the session is locked is covered before the lock screen has drawn anything on it.

Before the disk is open, Plymouth knows only the pixel size of each display. Doma looks for the mode of Main and takes the first match. If none matches, it uses the largest available picture. It checks again when displays come or go. When the firmware reports a closed lid, the panel's native mode is skipped if another mode is available. Two identical modes and a hardware mirror cannot be told apart here. After disk unlock the greeter uses the display name in the running system.

**What shows on several displays** is decided by `compositor/src/backend/drm/layout.rs`, for real displays and for those of a virtual screen. `Super+P` goes from the compositor to the session manager and from there to the taskbar, like the keys for the volume. The taskbar opens the list and tells the compositor what was chosen with `project` on `desktop.sock`, which does it at once. Display Properties sends the same line. What makes a display dark is on trial like a layout that was moved: the compositor goes back by itself. `was` in `displays` says what that would be, and then the taskbar asks and writes it to the profile after a yes, whoever has sent the line. Otherwise the one who has sent it writes it. The compositor knows it for each set of displays, by their names. The session manager sends all of them with `set-displays` after every start and every change of the profile.

**A display that shows the same as another one** is no part of the desktop. No program hears of it, so nothing is there twice: no taskbar, no lock screen, no window that is shared. It has a rhythm of its own and draws when the first one has something new, and not otherwise. With just as many pixels, it draws the same list of windows once more, with the pointer in a plane of its own if its card has one. With other pixels, the picture of the first display is made once more in memory, where only what is new is drawn, and then made to fit. During sign-in and locking the copies show only the backdrop, so the password appears once. The session counts as locked only when these displays are covered too.

## Who plays a sound

The session manager, and nobody else. It is there all the time anyway, knows most of what happens itself, and can tell when it is better to stay silent. [Design](DESIGN.md#sounds) has the rules, and `services/session-manager/src/sounds.rs` carries them out.

| What happens | Who says so |
| --- | --- |
| Signing in, leaving, the lock, a low battery | The session manager itself |
| A device is plugged in or out | udev, over a socket of the kernel. A filter in the kernel lets only USB and memory cards through, so that a battery that says every few seconds how full it is wakes nobody |
| A question, a warning, a mistake | The toolkit, when a window with such a message opens |
| A notification | Doma's notifications, unless the app has a sound of its own |
| The Trash was emptied | Explorer |
| Something covers a whole display | The compositor, for the session manager alone |

- **Programs say what has happened, and not what to play:** `Sound("question")` of `os.doma.Session1`. They don't hear whether it was played. `Hear` is for the button **Play**: it plays at once, whatever the rules say, and returns when it is over.
- **The sounds are files,** `share/doma/sounds/question.wav` and eleven more, 2.4 MB together. `crates/tunes` works them out while Doma is built. No program does that while somebody waits.
- **A file of somebody's own** can come from a stranger, together with a profile. A small reader in `crates/platform/src/sound/clip.rs` believes nothing that its head says, and takes no more than 10 seconds of it. If it can't be read, Doma's own sound plays.
- **At rest there is no connection to PipeWire.** Each sound opens one, sends everything at once, and closes it when it has been heard.

## Mail

[Mail](DESIGN.md#mail) asks Gmail for one inbox at a time. A worker owns its IMAP connections and answers the window with the account, mailbox version and message number. A late answer for another message can't take the place of the one you're reading.

The profile service imports the previous local account list and divider once. Mail waits for the selected profile before opening an inbox. It follows profile changes and restores the selected account by address, even after the list is reordered. Restoring another profile never deletes local drafts or keys. A reply in progress finishes in its original account before a switch.

Mail checks the selected inbox on opening, on switching accounts, on **Refresh** and every five minutes while open. A separate IMAP connection waits in IDLE for the selected inbox, so opening Drafts on the worker connection doesn't interrupt delivery notices. Account changes close the old listener. A lost connection reconnects with a delay and checks for missed changes. A burst of notices during a fetch causes one follow-up check.

The first request reads only headers and flags. Selecting a message reads it with `BODY.PEEK`, which leaves the read flag alone. Replies carry the original message ID in `In-Reply-To`. The worker submits a reply once over SMTP. If Gmail accepts it but marking the message or removing the draft fails, Mail reports that separately.

**Offline search.** After a successful inbox check, a separate low-priority worker opens All Mail read-only. It reconciles a complete list of eligible messages, using Gmail message numbers to discard duplicates. It gets just the missing text in batches, starting with the newest messages. Each saved batch updates the window's progress and can be searched immediately. A broken connection leaves earlier batches available.

The local reader runs independently of Gmail. An edit cancels older searches, and the window checks the request number again before displaying results or a preview. An index update repeats the current search while keeping the selected message where possible. All Mail and Inbox can have the same UID and UIDVALIDITY for different messages. Each message ID includes its account and folder so an explicit action reaches the correct message.

On opening formatted mail the worker starts its own executable again as `doma-mail --render-message`, before the toolkit opens a session. The [isolated process](SECURITY.md#mail) reads sealed input from an anonymous file and writes only pixels to a second one. The window keeps the original plain text throughout.

The picture downloader has a separate thread. A blocked site cannot hold up a Gmail command. The window gives it the approved URLs for one viewing of one message. Switching the message or the account cancels any outstanding downloads. Both rendering results and picture updates carry a request number, so a late reply cannot affect another message, even on a second visit to the same one. The window combines several arrivals into one redraw when the renderer is busy.

The Inbox worker looks for checked pixels before the first render. Each private file has a checksum and a name derived from the receiving account, Inbox UIDVALIDITY, UID and full picture URL. The downloader checks again before contacting a site. After an allowed download it saves the pixels and a copy of the formatted message so that it can be opened offline. Mail checks the message against the current Inbox list and uses its latest read flag. The oldest files go first when an account reaches 256 MiB or 2,048 files. There is no background refresh.

A reply is saved locally while you type. After a pause or on closing, Mail compares the draft in Gmail with the one it last saw. It adds a replacement before retiring the old copy. If both drafts changed, it keeps both until you choose. [Security](SECURITY.md#mail) describes what stays here.

Sender logos have their own worker. When the Inbox is active, Mail calculates the visible rows from the scroll position and the viewport after layout. It leaves out the extra rows prepared for scrolling. A change of view cancels obsolete work. Each batch has up to 32 distinct domains, with at most 40 requests a minute. Mail checks its private cache before making any request. It keeps up to 256 entries per account, with checked pixels for 30 days and missing logos for one day. It uses no timer for expiry or retries.

## Printing

CUPS prints. Doma's own programs talk to it in IPP over its socket, `/run/cups/cups.sock`, without its libraries (`crates/printing`). Three things make sure that a computer with a printer rests as well as one without:

- **CUPS runs only while it is needed.** systemd starts it with the first question, and it ends about two minutes after the last document: one until its title is gone, and one more. Its own pages for the browser are off, because it would never end with them. Each question of Doma is a connection of its own, and none stays open.
- **It says when something changes.** Doma asks it once to send a signal on the system bus for every change, and it remembers that across restarts. The taskbar and the folder listen there and look only then. The signal that CUPS starts or ends is ignored, or looking would start it again without an end. While it tries in vain to reach a printer, it says so every few seconds, and then Doma looks less and less often, at last every 20 seconds.
- **Nothing looks for printers all the time.** `cups-browsed` is off. Only **Add Printer** looks, while its list shows, and so does an app while it asks where to print.

A printer in the network that needs no driver is found over Avahi, which runs while printing is on. One on USB speaks the same language with `ipp-usb`, which udev starts when it is plugged in. CUPS leaves out what its own computer announces, so **Add Printer** asks Avahi for that one itself (`crates/printing/src/here.rs`). CUPS asks each new printer what it can do and makes what it needs from the answer.

Notepad, Paint and Picture Viewer print with one program, `doma-print`. An app starts it, writes what it wants as one line of JSON to its standard input, and then the text or the pixels, so nothing of it is ever in a file. It makes a PDF (`crates/pages`) and hands that to CUPS in one request, with title, copies, sides, colors and paper. Each letter is in the PDF once, as an outline with the text that it stands for.
**A printer that needs a driver** gets it through the profile, like an app. `crates/printing/src/drivers.rs` finds the model in a list that is compiled in, and Printers asks the profile service for one job after the other: write `printing.drivers`, build, activate. CUPS starts again with the driver in its folder, and only then the printer is added, with the name of its description from the list. As long as that goes on, the program of Printers stays, also without a window.

**The computer's queues** are in [the profile](PROFILES.md#settings-in-domas-apps). The profile service applies them at sign-in, after a change to the settings and after system activation. It asks CUPS only while printing is on. A queue that needs a driver waits for that driver. CUPS keeps the working queues and documents. Only a successful action in Printers or the first import after an upgrade brings a choice back to the profile.

With printing off, there is none of this in the system (`nix/modules/printing.nix`), and the taskbar only looks whether the socket is there.

## Rust builds

**Three destinations.** The launcher either starts ordinary Cargo, asks the local build server, or sends work to the selected remote server. Turning Build server off always returns to ordinary Cargo. A selected server that cannot be reached fails the command. The launcher never retries a program or a test on its own.

**The server starts before the profile says so.** When somebody changes the settings of Build server, the profile service starts the server first and saves the profile afterwards. If the server doesn't start or somebody cancels that, nothing was saved, so no commit can have it. A profile that arrives in another way, such as with **Get changes**, a visit or an edit by hand, stays as it is. If the server can't follow it, Doma goes on with the settings from before. It tries again when a setting of Build server changes or is applied again, and at the next sign-in.

**The first start gets its tools beforehand.** They are about 1 GB, and a change that waited for them would keep every other setting waiting, too. So the profile service only remembers what somebody wants and has `doma-build-tools.service` download them. The profile, the settings and Cargo stay as they are meanwhile. Once the tools are here, the service makes the change as above, which takes seconds, and shows a balloon if the window is closed. **Stop** ends the download or the start, so there is nothing to take back. A profile that arrives with the local server on, also at the first sign-in on a new installation, waits in the same way. Without a network, it begins again once there is one. **Stop** then changes the profile to what runs here, or the next sign-in would begin again.

**The wait is a file that a lock keeps true.** Every window reads `wait.json` in `~/.local/state/doma/builds`, and watches it instead of asking. It counts only while the profile service holds `wait.lock`. After a crash, a sign-out or a power cut, the lock is gone and with it the wait. The bar follows what Nix says about its own downloads (`Download` in `services/activation-helper/src/nix.rs`). If Nix can't reach its cache, Doma ends it before it compiles a compiler. `services/build-server/src/wait.rs` and `services/profile-service/src/first_start.rs` have all of this.

**Newer tools never hold up a start.** When an update of Doma brings a newer Rust, the server starts with the tools it has. The same unit gets the newer ones in the background, and the next start takes them.

**Install from a folder** needs a selected local or paired server for a new build. The profile service freezes the source when you click **Install**. The activation helper asks for the Linux programs and generators in its installed recipe. The server checks the request and the workspace against its own copy. It accepts changes to program source, including tracked edits, while the dependency locks, manifests, toolchain and boot menu inputs must match.

The server keeps a private Cargo worktree and target folder for each client. It asks for missing files, applies the frozen snapshot and runs the same locked build as for [finished programs](#finished-programs). A Folder has its own cache so another Cargo job cannot replace its outputs. [Build Monitor](DESIGN.md#build-monitor) shows the queue, Cargo progress, resource use and transfers. The local route writes one report. A paired build leaves a report on each computer.

The activation helper checks the returned programs on this computer, adds the installed boot menu when its inputs match, then asks Nix to assemble the system. Each system records a fingerprint of these inputs: the source of the menu, its dependencies, the Rust version and the four files that it is drawn from. The source in the Folder compares it with its own (`nix/archives/boot-inputs.nix`), so a new icon elsewhere changes nothing. Systems up to 1 January 2027 have recorded every icon, and newer sources still accept that if all of them are the same. A source from before that change refuses a newer system. Bring the Folder up to date then, or install a published version. An update from GitHub brings its own boot menu and compares nothing. A changed source waits if Build server is off, set to normal, unavailable or incompatible. An unchanged source can reuse the installed Folder programs for a settings change. A version still on disk can be activated again through History. [Upgrading an older Folder](INSTALLER.md#where-doma-comes-from) takes a published version first.

With a server selected, the activation helper also puts together the initial [app set](#the-app-layer) on this computer. It can use packages already here and download signed packages. Only the recipe for the folder of links may run for the set. If a package needs compiling or an app is missing, the update stops before switching. The system keeps that initial set until the system itself is cleared away. Later changes to apps still use the app layer.

**The local route uses a private Unix socket.** Both ends check the user. The launcher writes the single report and handles cancellation. The service uses the same queue, worker and private build environment as a remote job. It needs no TCP port or pairing code. It gives the worker a filtered view of the project, with copy-on-write clones of changed files where supported. On other filesystems it copies those changed files. The worker never receives an entire home folder, the live checkout or a writable mount of the user's target folder. Only the requested outputs and checked lockfile changes leave the worker.

**Apps in rooms use the same servers.** The launcher finds a socket in its room, and `doma-room` starts `doma-build-server for-room` outside for each build. That process looks up the choice in Build server, gives the worktree a key of the app and writes the report, which names the app. The local server takes the files over its private socket, as it would from another computer, and never opens a path from a room. An app with **Allow everything** that keeps a room, such as a Debian package, has your files anyway. So its launcher uses the routes that it uses outside of a room, such as the private socket. Both ends still check the user, although neither may be able to see the PID of the other.

**The laptop owns the files.** The [Cargo launcher](DEVELOPMENT.md#building-rust-on-another-computer), `doma-cargo`, sends one job to the PC. It describes each file by its path, kind, mode and content hash. The PC asks for missing content. A second worktree can therefore use the same files without another upload. The PC applies additions, changes and deletions to a private copy. Unchanged files keep their times so Cargo can tell what still needs compiling.

**The PC owns the queue.** The server holds the worktree until its results have gone back. If another command had to wait for that worktree, the server asks the launcher to scan it again once the wait ends. This includes edits and lockfile updates made during the wait. Both local and remote builds do this before taking a compiler slot. Other worktrees have their own copies and target folders. They can build at the same time. The server divides the available processors among jobs and gives interactive jobs a turn ahead of background work. On the laptop, `tests/queue.sh` leaves those jobs to the PC.

Cargo reuses the worktree's incremental build. For ordinary development links the PC prefers `mold` when available. It respects an explicit linker.

**The tools come finished.** The first start of a server downloads the compiler, Clippy, the linkers and the libraries from cache.nixos.org and compiles nothing. `rustc`, Cargo, Clippy and rustfmt come from [a nixpkgs of their own](DEVELOPMENT.md#when-rust-moves), because the stable one has the last two only for an older Rust.

**Across projects.** The server keeps downloaded dependencies. On kernels with Landlock version 3 or later, `sccache` also shares compiler results for non-incremental Rust libraries. It checks each compilation separately. Two projects with different lockfiles can reuse a library when its version, source, features, dependencies, compiler, target and flags match. Checks and Clippy can reuse both library metadata and libraries built for the host. The requested check and Clippy's linting still run in the project's own build. Executables, build scripts and procedural macros stay out of this compiler cache.

**Sharing Cargo dependencies.** For ordinary development commands with a lockfile and Cargo 1.100 or later, the server can prepare dependencies in a separate sandbox. It uses the manifests and empty Rust programs in place of the worktree's code, with no network, extra devices or test runs. Only a successful preparation can add finished crates.io units and their fingerprints to the cache. The server keeps these files separate by client, workspace, external dependencies, profiles, tools, environment and permissions. Editing a local package can leave the external dependencies unchanged. Skipping a download still requires matching manifests and lockfile. The server copies missing units into each private target and lets Cargo check what is fresh. The actual job runs with its own files and permissions. A preparation that fails leaves that job to Cargo as usual.

**When several worktrees are new.** One background job can prepare dependencies for several others. For matching settings and empty targets the server estimates the overlap from `Cargo.lock`, ignoring test filters. Even with different `-p` selections, a job can wait for one already preparing at least half its registry dependencies. This wait takes no build place and ends after at most two minutes. A failure or cancellation lets another job try. The others can start as soon as preparation finishes, before the first job builds the real project or runs its tests. Warm, unrelated and interactive work can go ahead. Interactive jobs may pass the oldest ready job three times.

**Limits belong to the build computer.** The scheduler divides processor slots among simultaneous jobs. The installed service sets processor and memory limits on the whole systemd unit, including all workers. The shared compiler cache defaults to 16 GiB. A limit of zero disables it. The worktree targets and downloaded dependencies use separate space. History keeps 300 reports by default. Trimming history leaves running jobs alone.

**The result comes back to the right worktree.** The client translates paths in diagnostics and Cargo's machine-readable messages. It brings back requested files and checks that the local `Cargo.lock` hasn't changed before applying an update. The PC keeps intermediate files. Both computers write a report and a separate log. [Build Monitor](DESIGN.md#build-monitor) follows changes to those files without polling. [Security](SECURITY.md#the-build-server) describes the connection and the sandbox.

**The tray follows live reports.** The worker reads Cargo's progress line and test suite counts and sends them with the stage updates. Each active report has a marker in `history/running` for the lifetime of its recorder. The taskbar watches for settings changes, report replacements and closing markers. It checks the recorder's process and start time before showing a job, and leaves past reports and logs alone.

**Live CPU and memory belong to a job.** Once a second while Cargo or a Folder build command runs, the supervisor reads the private process list in that job's sandbox. CPU is the change in processor time since the last reading, including children that have already exited and been collected by a parent. As in Task Manager, 100.00% means one logical processor. Memory is the sum of proportional resident sizes, so each process pays only its share of shared pages. The supervisor stops sampling when the command exits.

The server sends readings over the build connection when the launcher supports them. The two computers agree on support for Folder readings before sending the request or any source files. A reading expires after three seconds. Totals cover running sandboxes in this history, grouped by build computer. Each total carries the number of jobs measured for CPU and for memory. Waiting and transferring files between computers are separate from running a build. Finished reports keep CPU time and peak memory.

## Where a setting can be

A change can be in your profile without being active, committed or pushed. [Your changes](DESIGN.md#your-changes) shows each gap on its own, because closing one doesn't close the others.

```mermaid
flowchart LR
    profile["Profile on disk"]
    system["Running system"]
    commits[("Local commits")]
    remote[("Your repository")]

    profile -->|"build and activate"| system
    profile -->|"commit"| commits
    commits -->|"push"| remote
    remote -->|"get changes"| profile
```

A system can be built from changes you haven't committed. Every generation records the snapshot it was built from, so Doma can always say what is running.

## What happens when you change something

1. The app asks the profile service for the change.
2. The service checks it against the schema and writes it [where that setting is stored](PROFILES.md#three-questions-about-every-setting).
3. It applies the change in the way that setting takes effect.
4. The sign in the tray and **Your changes** update.

Two changes are written last, once they have worked: a display layout, after you confirm it, and a folder to keep, after its files are safe.

For [automatic commits](PROFILES.md#automatic-changes), the service remembers which setting each window changed and what its value was before and after. Closing that window or leaving it alone for 30 seconds makes its changes due. What still needs installation or activation waits for news of it. The service checks the contents again as it makes the version. Hand edits, files staged in Git and changes to included files stay for review. Without a Git author, the changes wait for a name and email.

The service remembers which versions it may push to which repository. A push sends the whole line of earlier versions, so an earlier commit outside that list leaves the push to the owner. Doma checks that strangers cannot read the repository and never forces a push. A new commit during the two minutes after an automatic push starts gets one more push at the end of that time. Manual pushes and the last attempt at sign-out skip that wait. Offline, the versions stay here for the next connection, wake or sign-in. There is no repeating check.

| Activation | Examples | What Doma does |
| --- | --- | --- |
| Immediate | Volume, brightness | Applies it directly |
| Live reload | Wallpaper, night light, displays | Refreshes without a rebuild. Reverts an unconfirmed display change |
| Live reload | Apps | Downloads what is missing, then moves [one link](#the-app-layer) |
| Rebuild | Services, [some apps](#apps-that-need-a-part-of-the-system) | Builds first, then asks before it activates |
| Restart | Kernel | Prepares the next boot and keeps a working generation |

Builds run in [Nix's sandbox](https://nix.dev/manual/nix/stable/command-ref/conf-file.html#conf-sandbox), which can't read your home folder. Only the last step needs root. You approve a snapshot together with the hardware settings. The helper then works out for itself which system those two lead to, and switches to that one only. It doesn't trust what a finished build says about itself, because any program you run could have started one.

## What goes through a build

In a **build**, Nix reads your profile, puts together a complete system and stores it on the disk, read-only. The computer boots the result, a generation, and not the profile itself.

Only what is a part of the system goes that way: services, drivers, the kernel, your account, stored passwords and [a few apps](#apps-that-need-a-part-of-the-system). All other apps are [beside the system](#the-app-layer). The session reads everything else straight from the profile, such as the wallpaper, shortcuts and the folders to keep. ([Why](DECISIONS.md#small-settings-skip-the-build))

This has three effects worth protecting:

- A new wallpaper is still there after a restart, although nothing was rebuilt.
- A kept folder is still there after you boot an earlier version, although that version was built before the folder was kept.
- [History](DESIGN.md#history) can move between versions at once when they differ only in such settings, or in apps that are still on the disk.

Apps were the first to leave the build. [Fast changes](FAST_CHANGES.md) is the plan for services and the remaining settings.

Two programs can't read the profile directly. The greeter runs before anyone has signed in, so it finds your name and your keyboard layouts in a small file in `/persistent`. The folder helper keeps a plain copy of the list of folders there. It can then mount them before you sign in, and after you go back to a version of Doma that can't read a newer profile.

### Finished programs

**One Cargo build supplies a whole version.** The [selected Build server](#rust-builds) uses a persistent checkout and the locked workspace for main, releases and patches. It keeps optimized dependencies, the compiler chosen for each package and the chosen linker. LLVM and Cranelift can work on different packages in the same build. LTO is off. The server can reuse unchanged work on the next edit.

The [release tools](DEVELOPMENT.md#finished-programs) check the Linux executables, including privileged helpers and the programs that draw pictures and write data. The firmware needs a separate target. A checked boot menu can be reused while its inputs match.

**The source names every input.** A complete list in `nix/archives.json` (format 2) gives the version, x86-64 Linux platform, source commit and exact programs. It has no base version to install first. Doma uses the list in the chosen commit, and no release has a copy of it.

### App archives

Each archive in the entry `programs` on GitHub contains one file. For example, `doma-calculator-<sha256>.tar.zst` contains `bin/doma-calculator`. The list gives the location and the size and SHA-256 of both download and executable. Unchanged files keep their earlier entries. Only changed programs need a new upload. A computer can skip versions and reuse what it already has.

**Nix assembles the system on this computer.** It [checks each archive](SECURITY.md#finished-programs) and sets the Linux loader and library paths, including graphics libraries and PAM. The generators supply the catalog, sounds, pointers and startup pictures. The programs, data, service files and a copy of the list in `share/doma/archives.json` belong to that version. Earlier versions keep their own links for rollback. A missing or invalid file stops the update. There is no compilation fallback.

Doma's programs use the libraries pinned by the Doma source's own `flake.lock`. Updating the profile's nixpkgs can change apps and system packages independently. [Fixes for the programs' libraries](SECURITY.md#finished-programs) come with a new Doma.

#### Older sources

**The finished programs of every version before 0.3.0 are gone.** They were in two package caches on GitHub, `programs-releases` and `programs-main`, and the source named them in `nix/programs.json`. Both go once 0.3.0 is out, so that only `programs` is left. Doma 0.3.0 asks neither.

- **A version that this computer had before** is still in [History](DESIGN.md#history), with its programs. Going there downloads nothing of Doma.
- **Any other older version is refused,** in Doma Update and wherever else a system is made. Compiling it would take hours. The activation helper first has Nix say what it would do, and stops if Doma would have to be compiled. A commit of the official repository from before the first complete list is the same.
- **Whoever chooses a folder** with such a source still has it compiled.
- **A setup in your repository that names an older release** comes back with the Doma of the installer, which says so at the end. After **Restore…** in **Getting started**, Doma Update offers the newest version. ([Proposed](DECISIONS.md#filled-in-by-these-docs))
- **A fork** can still have two caches of its own for such a source. They are asked only while its system is built.

**A computer with 0.2.x updates and gets apps as before.** Its Nix warns that the two addresses are no package caches, and goes on without them. An update needs nothing from there: the older updater sees no legacy list to fetch and lets the chosen version assemble its own checked programs. Its estimate can be unknown. Only one small program can be missing, which draws the name of the computer, because nothing keeps it on the disk. The next change of a system setting on 0.2.x compiles it then, and up to 0.2.3 the next new app does. That took one minute on a fast PC, with 380 MB of tools to download. It was tried on 31 December 2026 with the real Nix and the real programs of 0.2.6, and not on a real computer.

### What a check for updates asks

You may be on the internet through your phone, so a check only asks. Everything large waits for **Install**. These are the bytes that came over the network on 26 December 2026, with everything around the answers:

| | A check | Before that day |
| --- | --- | --- |
| Nothing is newer | 20 KB | 20 KB |
| Doma is newer | 90 KB | 6.7 MB, and right after it all of its programs, about 130 MB |
| nixpkgs is newer by 3 days | 170 KB | about 80 MB, and right after it everything that had changed |
| Both, and nixpkgs by 6 days | 400 KB | about 90 MB, and the same |

- **A folder on this computer** takes the place of the Doma repository. The profile service compares the files under `doma-source/` in a fresh snapshot with those recorded in the running system. In a Git repository this includes edits and deletions of tracked files. A local change comes first, even offline. **Install** freezes the source as it is at the click. It checks that the folder choice and the profile still match the offer, skips the build if the edits were undone, and activates only that frozen snapshot. The profile and its lock file stay as they are. When the source matches, a check follows the package set in the profile’s lock file as usual.
- **Doma** asks for the commits of its branches and tags, the titles of the newest commits, `flake.lock` and the list of finished programs. For a complete list it adds the sizes of changed archives. The estimate can be unknown if the list can't be read. On the release page the lines [In short](DEVELOPMENT.md#in-short) say what is new. Whoever wrote them could be a stranger, so Doma cuts them to a size, takes out what can't be seen, and only links to the repository that the profile names.
- **nixpkgs:** which commit is the newest in the channel, and what people wrote about the changes since yours. nixpkgs describes each of them in one line, such as `curl: 8.17.0 -> 8.18.0`, and says there which security holes it closes. Git can send these messages without any files, about 50 KB for a day. The next check asks only for the ones after that. If more than 14 days lie in between, a check reads none of them.
- **After the click** come the sources (7 MB for Doma, 55 MB for nixpkgs), the list of everything in the new nixpkgs (11 MB), and then whatever your system needs of it. Nix knows how much that is before it begins.

**On a connection that costs,** Doma does nothing without a click: neither the daily check nor the look for [new versions in your repository](#getting-changes-from-your-repository), and it gets no app that has been missing since the start. NetworkManager knows such connections, and recognizes most phones by itself. Both are made up for once there is another network.

**Install** is one request to the profile service, `InstallUpdates`, and closing the window doesn't end it:

1. The service downloads the sources and writes the new `flake.lock`, in a copy of the profile. Links are copied as links, so nothing from outside of the profile gets into it.
2. It builds the whole system and its [set of apps](#the-app-layer) with it, and starts every app once. The activation helper makes that system ready.
3. It writes the new versions into the profile. Up to here, nothing has changed, and **Stop** works.
4. It activates the system that was tried out, with a job of its own. Changes that weren't active yet take effect with it. The window has named them, and sends their names along. If there is another one by now, the service leaves this step to the owner.

A window of a newer Doma can meet an earlier service, which only knows `Update`. That ends after step 3, and the window asks for the rest itself.

**Changing the source** starts with a review in [Doma Update](DESIGN.md#doma-update). `OpenOn` freezes the candidate. For a folder, `FolderPreview` compares that snapshot with the running one. The snapshot records the local Git commit and whether the frozen files differ from its tree when Doma can tell. Only a known line of commits from the running version to the chosen one gives a count. A file comparison still works with a running Folder snapshot that predates the record of its commit.

**Use this source** sends the reviewed snapshot to `PrepareSource`. The profile service prepares the system and waits. `SourcePreparation` lets a reopened window find the job or the prepared snapshot, even when the two folders have the same profile settings. **Activate** switches to the prepared system.

**Stop** ends the job in the profile service, and with it Git and Nix. Nix's own service notices that nobody waits for it any more, and ends its downloads and builds, too.

### Versions before a build

Before a build, the profile service makes `flake.lock` fit the Doma build that the profile names. Otherwise another release would be the old code with a new number. It leaves the file alone for a setup that was just reviewed, on the way through History, and for a folder.

## The app layer

Your apps are beside the system and not in it. So a new one takes a download and no build, and nothing else changes. (How it works inside is [proposed](DECISIONS.md#filled-in-by-these-docs))

- **An app set is one folder of links** to what the apps of a profile bring: programs, menu entries, icons and the list of file types that they open. Nix makes it, and it never changes. With another app, there is another set.
- **One link says which set counts:** `/nix/var/nix/profiles/per-user/<name>/profile`. Every session looks for apps in `/etc/profiles/per-user/<name>`, which leads to that link.
- **The profile service makes the sets and moves the link.** It runs as you, and nothing of it needs root.
- **Each system brings the maker of its sets,** a small Nix file at `doma/make-apps.nix`. It takes the apps from the same nixpkgs as the system. So a set fits its system, such as the graphics drivers, and working it out needs no network. With the same versions, the same apps are the same set on every computer.

### From a click to an app

1. **Install** writes the app into the profile, as it does with every other change.
2. The profile service compares the apps that the profile names with those in the set. Each app that is missing gets a job of its own.
3. Nix works out a set with that app, downloads what is missing, checks it and puts the set together.
4. The service waits until all of it is safely on the disk. Then it moves the link in one step, and the app is there.

- **A small app doesn't wait for a large one,** and one that can't be had keeps no other out. Three download at the same time, and the others stand in line.
- **It doesn't matter where a wish comes from.** **Remove**, **Discard**, an edit by hand and **Get changes** only change what the profile names. The rest is the same.
- **Nothing repeats by itself.** What went wrong waits for **Retry**, for another change of that app, or for your next sign-in.
- **Whoever is running already hears of it.** If an app brings services for the session, the message bus and the service manager read their files again.

### Apps that need a part of the system

Some apps bring files that only count in the system's own folder, `/run/current-system/sw`: rules for polkit, and services for the message bus of the system. Steam needs settings of the system. These apps are a part of the system and go through a build, as services do. [Software](DESIGN.md#software) says so before.

About 300 names are in [`needs-system.txt`](../crates/profile/src/needs-system.txt), such as Steam, 1Password and Bitwarden. [A script](DEVELOPMENT.md#when-nixpkgs-moves) makes that list from what is in the packages. Two versions of Doma can have different lists, so each system brings the one that it was made with.

### Apps from Flathub and from files

These apps aren't in the set, because Nix doesn't make them. They are in folders of their own in `~/.local/share/doma`, always run in [a room](APP_ISOLATION_DESIGN.md#flathub-and-downloaded-files), and need neither a build nor root. [App isolation](APP_ISOLATION.md#where-apps-come-from) says what you see of them.

- **An app from Flathub is in the profile,** with its version. The profile service compares that with what is there, as with every other app, and the program `flatpak` gets or removes what differs, one after the other. So **Discard**, **Get changes** and History work for them, too.
- **A [Debian package](APP_ISOLATION.md#debian-packages) stays on this computer.** The profile holds the choice of repositories. Software reads the local lists. The profile service gets the signed lists and packages, then installs the app and its dependencies in the same place as apps from files. Newer versions come through Software.
- **An app from a file can be in the profile,** by the address and the SHA-256 of the file. Otherwise it stays on this computer, too. The program `doma-downloads` has it unpacked, with a job of the profile service. A double-click leads to the wizard, `doma-app-wizard`, which has the service do all of it.
- **Each needs a part that nobody has before:** `flatpak`, or the usual Linux around downloaded apps (`nix/rooms/fhs.nix`). It comes with the first of these apps, from the nixpkgs of the running system, and a link keeps it from being cleared away.
- **Newer versions from Flathub come with [Doma Update](DESIGN.md#doma-update).** A check asks Flathub for one list, some kilobytes if nothing is new, and once more for each app that has another version there. **Install** gets the new versions beside the old ones and then writes all of them into the profile in one step. This doesn't wait for the system, and doesn't fail with it.
- **What hangs is stopped:** `flatpak` after 10 minutes without a word, and unpacking after 2. Both can also be cancelled.

### Which version an app has

**Installing an app never changes another one, and never begins an update.** A set for now is always made by the maker of the running system. So while an update waits for **Activate** or for a restart:

- **A new app** comes at the version that fits the running system. With the new system, all apps change to their new versions together.
- **An app that only the newer nixpkgs has** waits, and comes with the new system.

Whatever switches to another system brings the set for it along, and makes it before anything changes:

- **You don't lose an app that way.** If one that is there now can't be had for the new system, **Activate** says so and switches nothing.
- **An app that is still on its way** doesn't hold it up. It comes afterwards.
- **If the system waits for a restart, its apps do, too.** The [start of the computer](#from-the-menu-before-the-start) moves the link.

### How long a set stays

A second link keeps each set from being cleared away. It is made once all of the set is safely on the disk, and the start of the computer only chooses among sets that have it. So a power cut can't lead to a set with empty files. The link goes when the set hasn't been used for 7 days, or for as long as Control Panel says. Then Nix clears away what nothing else needs. Some sets stay in any case: the present one, the one before it, those of the last two versions that were here, the one that **Return** leads to, and the last one of each system that can still be started.

### Systems with their apps inside

- **An installation and an image** have their set in the system. They have to work with nothing else around them. A new computer begins with that set, and makes every other one itself.
- **In the live system of an image, the apps stay as they are,** because nothing can be built there.
- **[A system from before the app layer](#versions-from-before-the-app-layer)** has all apps in it.

### Where the code is

| What | Where |
| --- | --- |
| The maker, and how a system brings it along | `nix/app-set`, `nix/modules/apps.nix` |
| The sets on the disk, and the link | `services/profile-service/src/sets.rs` |
| What is wanted and what is there, and the jobs between them | `services/profile-service/src/apps.rs` |
| Apps from Flathub, Debian packages and files | `crates/updates/src/flathub.rs`, `crates/debian`, `crates/downloads`, and `flathub.rs`, `debian.rs` and `downloads.rs` in `services/profile-service/src` |
| Which system and which set each version had | `services/profile-service/src/notes.rs` |
| The way to a version before the sign-in | `services/profile-service/src/start.rs`, `nix/modules/arrival.nix` |
| The list for the menu before the start | `services/activation-helper/src/names.rs` |

## Going back and forth

**A version is a commit, with its system, its apps and its settings.** There are two ways to an earlier one, and both lead to the same place:

- **From the [menu before the start](DESIGN.md#before-the-start)**, such as after a broken update. How that works is [below](#from-the-menu-before-the-start).
- **From [History](DESIGN.md#history)**, while everything is running.

Either way it is a visit. Newer versions stay, **Your changes** says which one you are looking at, and Doma doesn't build a newer one again until you ask.

Going to a version takes four steps ([proposed](DECISIONS.md#filled-in-by-these-docs)). Before the first one, Doma makes the system and the apps of that version ready, and downloads or builds what isn't on the disk any more. Until then, nothing has changed.

The system is the one that the [note](#from-the-menu-before-the-start) of that version names, also if it came with the installation or an older Doma has built it. So the first visit needs no build and no network for it. Doma makes another one ready if that one is gone, or if something has changed since that doesn't travel in time, such as a Wi-Fi password, the language or the keyboard.

The profile service only tells the activation helper the number of a version of the system (`SwitchAgain`). The helper looks for its system itself, and then does everything as with one that was just built: a new number, new tries, and the way back if anything fails. NixOS puts only the newest 20 numbers into the boot menu, so with its old number, a version could be missing there. A helper of version 0.2.3 or older doesn't know this, and then the visit builds.

An installation can have passwords in its system, too: with the recovery key, the installer builds in those of your repository. Each system says which ones it has, by the hashes of their encrypted files (`doma/passwords.json`). Up to version 0.2.3, a system doesn't say that. If a version names a password, and its system doesn't say that it has the one of today, History builds another one. A choice in the menu before the start stays with the one that is there.

1. Save uncommitted changes as a version of their own. It stays on this computer.
2. Put the profile of the chosen version on disk, as far as it concerns this computer. Commits, your own files, hardware settings, secrets, the lists of kept folders and included files don't change.
3. Apply the settings that need no build.
4. Move the link to the apps of that version. If the system differs, switch to the one that belongs to that version and this computer.

| What differs | What happens |
| --- | --- |
| Settings that need no build | They change at once |
| Apps | The link leads to [another set](#the-app-layer), and no system is switched. Open apps keep their version until you close them |
| Services, and apps that need a part of the system | NixOS [switches the running system](https://nixos.org/manual/nixos/stable/#sec-switching-systems). Changed services restart |
| Doma's desktop | It is [replaced in place](#replacing-the-desktop-in-place) |
| The kernel, drivers or a few core parts | The whole version waits for a restart, so that you never run a mix of two |
| What only shows while the computer starts, such as the unlock screen and microcode | The version is active at once. **Your changes** names this part until the next restart |

Doma knows which case applies before you click. NixOS can list what a switch would do without doing it, and Doma compares the kernel and drivers with the ones that are running. If a restart is needed, **Activate** has a sentence beside it that says why, such as *It needs a restart, because the kernel is new.*

After a switch, Doma compares the initrd that the computer was started with and the new one. The initrd is the small system that opens the disk. Doma looks at the files in it, because Nix often builds the same initrd again under another name. Firmware outside the initrd, and the boot menu, never count.

### From the menu before the start

systemd-boot starts a system, and many versions can share one. So three things work together to get to a version ([proposed](DECISIONS.md#filled-in-by-these-docs)):

1. **A note for each version.** The profile service writes down which system and which set a version had here, with a number, as soon as both are there. The version alone doesn't say that: the Wi-Fi passwords, the keyboard and the account [are those of today](DESIGN.md#history), so the same version can lead to another system next week.
2. **A line for each note in the menu.** A choice starts the system of that version, and leaves the number in the firmware for this one start.
3. **A small unit before the greeter,** `doma-arrival.service`. It runs as you and not as root. It reads the number, goes to that version as History does, and moves the link to its apps.

Nobody has to choose anything for the third one to matter. At every start, it sees to it that the link leads to apps that fit the system that has started. That is also how the apps of an update come after a restart.

**After you have signed in,** Doma makes that system the one that starts by default. So the next start leads to the same version, until you choose **Return** or **Keep this version**. If the computer starts again before anybody has signed in, the choice doesn't count any more, and the start leads to where you were. That can also be an earlier version that you were looking at.

**Until then, one thing is different from History.** The system is the one that the version had back then. If a Wi-Fi password, the language or the keyboard has changed since, the old one counts at the greeter, and also for the passphrase of the disk. After the sign-in, Doma builds that version with those of today and switches to it. Without a network, or on one that costs, it waits for another one, also beyond the next restart. If you have changed something in the meantime, it leaves everything as it is.

**Some versions have no line in the menu,** and only History leads to them:

- those that were never active here, such as most commits that came from your repository. Doma downloads nothing for a line in the menu, so a version with an app that isn't on this disk gets none
- those whose system or apps aren't on the disk any more
- those whose system is from before the app layer
- all but the newest 100

**What isn't committed has a line of its own,** at the top. It stands for the computer as you left it, and a start without a choice leads there. If you choose another one, your changes become a version of their own first, as in History.

### Versions from before the app layer

Up to version 0.2.3, a system had all apps in it. Such a system has no maker, and that is how Doma knows it.

- **History** goes there and back. The link stays where it is meanwhile, because such a system doesn't look at it.
- **The menu before the start** has a line for each such system, below the commits. Starting it changes only the system, and your settings stay as they are, as it was in those versions.

## Getting changes from your repository

You can change your repository without Doma, for example on GitHub, or bring back an older version there. Doma looks for new versions when you sign in, when the computer wakes up and when you open **Your changes**.

On a shared branch, if only other computers have pushed and those changes leave this computer's folder untouched, Doma can bring them in without activating anything. A competing push can be retried after that. The branch advances without a forced push. A change to this computer's installation ID stops the old installation taking over the new one.

When you choose **Get changes**, Doma takes these steps ([proposed](DECISIONS.md#filled-in-by-these-docs)):

1. Fetch the new commits.
2. Put both sides together, setting by setting and not line by line. Where both changed the same setting or file, ask. A file that was here before is never replaced without asking either. If both updated the locked versions, take the newer ones.
3. Show what would change on this computer.
4. If a folder isn't kept there any more, go on keeping it here. Otherwise its files would be cleared away.
5. Apply the settings that need no build, get the new apps, and build the rest. What was built then waits in **Your changes** like any other change.

With `automatic = true` under `[changes]` in the profile, it takes these steps without a click and activates the result. No window has that setting. It then waits for you only when both changed the same setting or file, when an app would be [allowed more](PROFILES.md#what-each-app-may-do) than now, or when a restart is needed.

A push that finds newer versions in the repository offers to get them first. It never overwrites them.

If the new versions come from a computer that [has taken the place](PROFILES.md#one-setup-for-one-computer) of this one, nothing arrives here. Doma notices it by the disks in `hardware.toml`, with which this computer couldn't start.

## Replacing the desktop in place

**When Doma comes from a local folder, an edit to an ordinary app can leave the desktop running.** The [Build server](#rust-builds) keeps the compiled libraries. The activation helper and Nix assemble a separate version from the approved snapshot, so History can put the previous version back.

The programs listed in `ordinaryApps` in `nix/package.nix` can change on their own. Each Folder build has a link to the same store file as long as the other programs and the data beside them stay the same. When the links match, the session manager keeps open windows and starts the new program the next time the app opens. It restarts the profile service so that it checks callers against the new build. Explorer also draws the desktop and owns all its folder windows in that one process. It follows the usual handover below.

An update to Doma's desktop doesn't end your session. The compositor is replaced while it runs, and your windows stay open. Three things make it possible:

- **The session manager owns the sockets** that apps connect to. It hands them to each new compositor, so apps never see them disappear.
- **Doma's own apps** save their state, start again in the new version and reconnect.
- **Third-party apps** connect through the app proxy. It keeps their connection open, remembers their windows and rebuilds them on the new compositor. An app in a room has a proxy of its own, which does the same.

Three rules come with it ([proposed](DECISIONS.md#filled-in-by-these-docs)):

- If the new compositor doesn't start, the session manager starts the previous one again.
- A locked session stays covered. A new compositor starts locked if the old one was.
- Saved state works in both directions, because History also goes back. A version ignores what it can't read. It may forget where a window was, but never unsaved work.

The session manager and the proxy hold the session together, but an update replaces them, too:

- **The session manager** becomes the new program without ending. It stays the same process, with the same sockets and apps. The new program first has to say that it can go on from there.
- **The proxy** gets a second one beside it. New apps connect through the new one, and the old one ends once you have closed the last of its apps.

If the running session manager is too old for this, or the new one can't go on, the old one stays until you sign in again. The desktop is replaced all the same, and **Your changes** says that something is left: *The rest of the Doma update* starts when you sign in again.

## How a computer starts

| Step | What runs | If it doesn't work |
| --- | --- | --- |
| 1 | The firmware of the computer. It has a list of what it can start | It takes the next one on its list |
| 2 | [Doma's menu](DESIGN.md#before-the-start), `EFI/doma/menu.efi`. It shows a picture for one second, and the versions if somebody presses `Space` | The firmware goes on with systemd-boot, which comes right after it on the list |
| 3 | systemd-boot. It starts the system that was chosen or the newest one, and counts the starts of a new one | The next system, see [When something fails](#when-something-fails) |
| 4 | The kernel, and the [unlock screen](DESIGN.md#unlocking-the-disk) | |
| 5 | `doma-starts-boot.service`. It [puts away](SECURITY.md#nothing-starts-by-itself) what would start by itself from the home folder and that nobody has declared | Nothing waits for it for more than 25 seconds. Nothing is put away then, and Control Panel says so |
| 6 | `doma-arrival.service`. It goes to [the version that was chosen](#from-the-menu-before-the-start), and moves the link to its apps | Nothing waits for it for more than 25 seconds. The profile and the apps stay as they are |
| 7 | The greeter | The next system, as in step 3 |

**Doma's menu decides nothing.** It tells systemd-boot which system to start, for this one start, and systemd-boot does the rest as it does without the menu. The menu loads systemd-boot before it draws anything, so there is always something to hand over to.

**A menu that is broken can't keep a computer from starting.** Before it draws, it writes a note, and takes it back once it got through. If it hangs, the computer restarts by itself after 30 seconds, and that start goes without the menu. It may try once more after that. If it gets stuck again, it stays away until another version of the menu is installed. Only if the processor itself stops, somebody has to hold the power button.

**Every activation brings the menu up to date,** with `nix/boot-menu/install.sh`. It replaces a file whole or not at all, and writes the firmware's list last. If the partition is full or the power fails, the menu from before stays. systemd-boot, its entry on the list and `EFI/BOOT`, where every firmware looks, are never touched. A menu that couldn't be installed doesn't stop an update.

**The version of an entry.** The builder of NixOS writes a sentence there, which systemd complains about each time it reads the entries, and which it sorts by. So `nix/boot-menu/install.sh versions` makes `Generation19-26.11.20261227.6aa7bc2` of it, one file after the other, and keeps the sentence as a comment. The builder names a file after what is in it, and would take away one that says something else, together with what is known about its starts. That is why the sentence is put back before a builder runs: by the activation helper, and by the program that the system starts its builder with. An entry that isn't as the builder has written it stays as it is.

**Which versions there are and what they are called** comes from the profile service. It tells the activation helper whenever that changes, and once after each start. The helper compares the systems with those that can be started, and writes `/var/lib/doma/activation/versions`. A small service takes that to the partition, which [isn't encrypted](SECURITY.md#what-anybody-can-read). It does so once in every start, too, because the power can fail in between.

### If something is wrong with the menu

- **Go past it once:** turn the computer on, open the boot menu of the firmware (`F12` on a ThinkPad) and choose **Linux Boot Manager**. That is systemd-boot with its plain list of all versions. **Doma** on the same list is the menu.
- **From within the menu,** **Other systems** leads to the same plain list.
- **Turn it off right now, without a build:** `efibootmgr` in Terminal lists the entries. If Doma's is `Boot0005`, `sudo efibootmgr --inactive --bootnum 0005` turns it off, and updates leave it like that. `--active` turns it on again.
- **Turn it off for good:** `doma.bootMenu.enable = false` in a Doma build of your own. The next activation takes away its files and its entry, and nothing else. A profile can't do that, because it [has no NixOS options](DECISIONS.md#no-code-in-a-profile).

The live system of an image and the installer don't have the menu.

## What survives a restart

Doma starts every boot with a clean root filesystem.

| Location | Survives | Holds |
| --- | --- | --- |
| `/` | No | Everything that isn't listed below |
| `/nix` | Yes | Packages, system generations, sets of apps, and the link that says which one counts |
| `/persistent` | Yes | Kept folders, the profile repository, and system state such as the machine ID, logs, the time zone, network connections, printers with what waits for them, and the sign-ins of services like Tailscale |
| `/boot` | Yes | Kernels, boot entries and the menu. [Not encrypted](SECURITY.md#what-anybody-can-read) |

[Impermanence](https://github.com/nix-community/impermanence) connects the system state in `/persistent` to its usual place, and the folder helper does the same for the folders in your profile. The profile repository is always kept. [Profiles](PROFILES.md#what-is-kept-without-an-entry) lists what else is kept, and which files right in Home the folder helper brings over.

**What belongs to an app in a room is kept, too.** Its home folder is in `~/.local/share/doma/rooms`, and what it may do in `~/.local/state/doma/permissions`. Both are in kept folders, so a no still holds after a restart. The home folder isn't in your repository. The answers are [in your profile, too](PROFILES.md#what-each-app-may-do). The app's cache survives as well, unlike `~/.cache`.

Every boot starts with an [empty Btrfs subvolume](DECISIONS.md#how-the-root-is-reset) as its root. The previous roots stay for 7 days, unless you change that in Control Panel.

For [individual files](PROFILES.md#individual-files), the folder helper records the paths alongside those of included files. Each boot brings the latest regular file from the previous root into the new one. If a boot stops halfway, the helper keeps the older root until the file arrives. A completed boot with no file at that path counts as a deletion. An editor can save by renaming a replacement over the old file because the file itself is never a mount point.

For folders, **Keep after restart** never loses a file on the way. ([Proposed](DECISIONS.md#filled-in-by-these-docs) steps)

1. Note in `/persistent` that the folder is about to move.
2. Copy it there. Compare the copy with the original, and copy again whatever changed in the meantime.
3. If a program still has files open in the folder, wait for it to close them, and name each such process with its PID instead of asking. It would go on writing to the old copy.
4. Mount the copy in place of the original.
5. Compare once more with the original, which is now hidden under the mount. This catches a file that was saved at the last moment.
6. Write the rule to the profile and remove the note.

The folder helper sends progress only to the profile service that asked it to move the folder. The profile service passes the current step and the list of processes to Explorer through the job on the session bus. If Explorer joins a move already in progress, it gets the current state at once.

If the power fails, the folder helper finds the note at the next boot and finishes the move from the previous root.

A rule can also go away: you take the tick from **Keep after restart**, or remove the entry by hand. The folder then stays as it is until the next restart. After that, the folder helper moves its files to the previous roots, where they are erased like all temporary files.

## One resolver, one snapshot

Everything that needs a profile gets it the same way. A resolver turns the source into a [snapshot](PROFILES.md#snapshots) for one computer, and the snapshot is what gets tested, activated or installed.

```mermaid
flowchart LR
    file["File or folder"] --> resolver
    link["Repository"] --> resolver
    edits["Local edits"] --> resolver
    resolver["Resolver"] --> snapshot["Snapshot with an ID"]
    snapshot --> tests["Tests"]
    snapshot --> activation["Activation"]
    snapshot --> image["Bootable image"]
```

The GUI, the `doma` command and agents all share this code. Two details matter when building it:

- **Local edits count.** The resolver takes edits and chosen new files without staging, committing or pushing them.
- **Build from the snapshot, never from the Git folder.** Nix copies only [files that Git tracks](https://wiki.nixos.org/wiki/Flakes) out of a repository, so a new wallpaper would silently go missing.

## What NixOS does

| Need | Doma uses |
| --- | --- |
| Immutable packages, drivers, services, and generations you can [go back to](https://wiki.nixos.org/wiki/Nixos-rebuild) | NixOS |
| Exact versions of every input | [flake.lock](https://wiki.nixos.org/wiki/Flakes) |
| Settings inside the home folder | [Home Manager](https://github.com/nix-community/home-manager), as a NixOS module |
| System state on a clean root | [Impermanence](https://github.com/nix-community/impermanence) |
| Passwords for services | [agenix](https://github.com/ryantm/agenix) |
| Disk layouts | [disko](https://github.com/nix-community/disko) |
| Bootable images | The [NixOS ISO builder](https://nix.dev/tutorials/nixos/building-bootable-iso-image.html) |
| Tests that need a whole system | The virtual machines of [NixOS VM tests](https://nix.dev/tutorials/nixos/integration-testing-using-virtual-machines.html), with tests in Rust |

The NixOS and Home Manager modules come with the Doma build and never from a profile. Doma reads the TOML, checks it, merges its parts and hands the modules the result as JSON. With a single TOML parser, Doma and Nix can't disagree about what a file says. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

**A Doma build of your own can add packages or change some.** `doma.apps.overlays` names files with [overlays](https://nixos.org/manual/nixpkgs/stable/#chap-overlays) for nixpkgs, and the system and the [sets of apps](#the-app-layer) both get them. With `nixpkgs.overlays` only the system would, so Doma stops such a build and says that. The same goes for a function in `nixpkgs.config`, because the maker of a set can only take what fits into a file. What is meant for the system alone goes into `nix/modules/setup.nix`.

## When something fails

| Failure | What must hold |
| --- | --- |
| A build fails | The running system is unchanged. The edit stays in the profile, and **Your changes** shows the error with **Retry** and **Undo** |
| An app can't be had | The other apps come, and those that are there stay. **Your changes** shows the error at that app, with **Retry** and **Undo** |
| Power is lost while apps come or go | The link leads to the set from before or to the new one, and each is complete. What was still on its way goes on after the sign-in |
| Power is lost while Nix downloads or builds | Nix can believe in files that never got to the disk. So after such a start, Doma looks at everything that Nix has got or made since the start before (`nix/modules/store.sh`). What is broken goes, and comes again when somebody wants it. What the computer runs with or can start stays, and so does the set of apps that counts, because they may well work without that one file. Nix waits for that, for a minute at most, and what is left is looked at in the next start. The greeter only waits in a Doma build with something in `doma.home` |
| Activation fails partway | The helper returns to the previous generation and says so |
| A new generation doesn't boot, or never reaches the greeter | An earlier one is in the boot menu, and starts by itself after repeated failures. systemd-boot [counts them](https://systemd.io/AUTOMATIC_BOOT_ASSESSMENT/), in NixOS since 26.11. It calls a boot good before any desktop is up, so Doma adds a check that the greeter has started |
| The unlock screen has ended, and the first text console is still in front | The greeter comes. Without help it would wait for its own console for ever, so Doma goes there first (`doma-leave-console.service`). Text may show for a moment |
| The version that was chosen before the start can't be reached, or it takes longer than 10 seconds | The computer gets to the greeter, with the system of that version. The profile stays where it was, and after the sign-in **Your changes** says why |
| An update doesn't start, and the earlier system does | The apps go back with the system. The profile stays the newer one, because nobody has chosen anything |
| A new compositor doesn't start | The previous one is started again, with the same windows |
| A display layout is unusable | The previous layout returns without any input |
| Power is lost while a folder is being kept | Every file is complete, in the kept folder or in the previous root |
| Power is lost while something is put away | It is in its place or in `~/.local/state/doma/put-away`, and complete. The next start finishes |
| The list of what may start is broken | It begins anew, and everything that is there counts as allowed. The broken one stays beside it |
| The profile was edited by hand | Doma picks up the edit and never overwrites it |
| The profile can't be read at sign-in | The session starts with the copy recorded in the running generation, and says so. The apps stay as they are |
| The permission service crashes | No app ends, and none may do more than before. The next one goes on with the apps that run |
| An answer can't be written into the profile | It counts all the same. Doma tries again with the next answer, at the next look at **Your changes** and at the next sign-in |
| The answers for an app can't be read | It may do nothing, and its next start asks as the first one did. What you had refused it stays refused. The broken file stays beside the new one. If it was the file for all apps, the camera and the microphone are off |
| The program that holds a room is cut off, or is missing in a build | The app ends with it, or doesn't start. Nothing of it runs without its room |
| The lock screen crashes or hangs | The session stays covered, and another one is started. That it hangs is noticed 10 seconds after somebody pressed a key |
| The program for the picture that comes when nobody is there crashes | The session stays covered. A movement opens it only if no password is needed yet |

## Where the code goes

The three kinds of code stay in separate crates: profile logic, apps, and adapters to the system. Rules such as folder inheritance can then be tested without a compositor or a running service. ([Proposed](DECISIONS.md#filled-in-by-these-docs) layout)

```text
apps/           one crate each, from Explorer to Minesweeper
cli/            the doma command
compositor/     windows, input, displays, and the nested and headless modes
crates/         libraries, such as profile, toolkit and platform
design/         the approved design, with pictures of Doma
docs/
nix/            NixOS and Home Manager modules, the maker of app sets, images, VM tests
profiles/       example profiles, such as amber
services/       what runs without a window, such as the profile service and the helpers
tests/          cases and fixtures
AGENTS.md       every folder with what it does, and its commands and tests
```
