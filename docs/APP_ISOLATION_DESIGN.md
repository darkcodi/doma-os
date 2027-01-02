# App isolation inside

How [app isolation](APP_ISOLATION.md) works, part by part, for whoever changes it. The owner decided [what an app may do](APP_ISOLATION.md#what-the-owner-decided). How it works inside was built and decided by the agent on 29 December 2026, and is [proposed](DECISIONS.md#app-isolation).

## The parts

```mermaid
flowchart LR
    manager["Session manager"] -->|"starts, in place of the app"| run["doma-room, outside"]
    run <-->|"may it?"| service["Permission service"]
    service -->|"shows"| ask["doma-ask"]
    windows["Control Panel, Explorer"] -->|"change answers"| service
    subgraph room["The room"]
        app["The app"]
    end
    run -->|"files, internet, programs,<br/>sound, message bus"| app
    portal["Portal, compositor"] -->|"dialogs, screen, clipboard"| app
```

**Nothing of this runs as root,** and nothing in the room is trusted. Everything that decides is outside: `doma-room` runs there as the owner, holds what the app wants, and lets it go on after a yes.

| Folder | What it is |
| --- | --- |
| `crates/permissions` | The rules, and the types that all parts share. **Read it first.** The trait `Gate` (`look`, `ask`, `may`) is all that a part knows of the owner |
| `services/permissions` | `doma-permission-service`: keeps the answers, asks, and shows the balloon about an old no |
| `services/room` | `doma-room`: makes the room and holds everything that belongs to it |
| `crates/room-files` | The owner's folders, as the app sees them |
| `crates/room-net` | The internet, as the app sees it |
| `apps/ask` | `doma-ask`: the window of the first start and every question |
| `crates/permission-windows` | What the windows with the answers share. They are in `apps/settings`, `apps/explorer` and `apps/taskbar` |
| `services/portal`, `services/app-proxy`, `compositor` | File dialogs, the screen, the camera, windows and the clipboard |
| `nix/modules/rooms.nix`, `nix/modules/room-sound.nix` | What a system needs for it |

## How an app starts

1. **The session manager decides whether the app gets a room** (`services/session-manager/src/apps.rs`). Doma's own apps, those of the system, Terminal and what isn't from the Nix store get none. Downloads and apps from Flathub always get one, and only Doma's own folders for them can have an app with such an ID.
2. **It starts `doma-room run --app ID … -- PROGRAM`** in place of the app. The scope `app-doma-<id>-<pid>.scope` holds the whole room, as for [every app](ARCHITECTURE.md#groups-of-apps).
3. **`doma-room` tells the permission service** on the bus (`os.doma.Permissions1`). At the first start, that one has `doma-ask` show the window. Meanwhile, `doma-room` finds out what the app needs of the Nix store.
4. **`doma-room` makes the room** and stays until the last program in there has ended. All **Yes** answers take this same path. The exception for an app from nixpkgs that already used the owner's home on this computer is below.
5. **A second start of the same app** goes into the room that is there.

If the permission service can't be reached, or if the build has no `doma-room`, the app doesn't start. It never runs free because something is missing. An app that the message bus would start goes the same way, because `nix/app-set` puts `doma-room open` into its service file.

IDs say where an app is from, so that a download can't take over the answers of another app: `firefox` for nixpkgs, which is the name of the desktop file, `flathub.<id>`, and `download.<name>.<32 digits of its SHA-256>`. The name can be cut at 40 characters, and the digits never are. Whoever wants to start something in a room that is open has to say its whole ID.

## The room

Three processes make it (`services/room/src/lib.rs`): `doma-room run` outside, a first stage that makes the network and the view of the disk and then becomes [bubblewrap](https://github.com/containers/bubblewrap), and a first program inside, which starts the app and ends the room.

- **The Nix store** has only what the app needs, as Nix knows it, and what every app needs of the system, such as fonts and graphics drivers (`store.rs`). The list is kept in `~/.cache/doma/closures`.
- **Paths are the same as outside.** Home has its usual path, with two things put together: the app's own home, `~/.local/share/doma/rooms/<id>/home`, and the owner's folders, which are [asked for](#files). `.config`, `.cache` and the other folders with a dot are the app's own, and nothing stands between it and them.
- **`/etc` and the environment** have what is on a short list, and nothing else (`etc.rs`). The computer is called `doma` in every room, and has another machine ID in each.
- **The message bus** goes through `xdg-dbus-proxy`. The list in `bus.rs` has the portal, balloons, the tray, and keeping the screen on. Doma's services, systemd and the passwords of other apps aren't there. For its own passwords, an app asks the portal for a key (`Secret`), which is another one for each room and which [Doma Keys](DOMA_KEYS.md) keeps.
- **The kernel** refuses what no app needs (`seccomp.rs`), about as strictly as Flatpak. Namespaces stay, because browsers and Electron apps make sandboxes of their own with them.
- **Devices:** the drawing half of the graphics card. `/dev/video*` only if **Camera** is on **Yes** at the start.

## Files

`crates/room-files` is a FUSE file system without a library and without root. `doma-room` mounts it in the namespace of the room and serves it from outside. An app that opens something waits in the kernel, and only that one call waits.

**Why FUSE and not `fanotify`:** `fanotify` doesn't see listing, renaming and deleting, and needs root.

- **What is a question:** opening a file, listing a folder, and each kind of change. What `ls -l` shows of an exact name isn't, because programs ask for the size before they open a file.
- **After a no, listing a folder is an error, never an empty list.** In a test, `rsync --delete` had emptied a backup after an empty list. A listing is also whole or an error, for the same reason.
- **Saving is no second question.** Programs write a new file beside the old one and rename it. Whoever may change `a.txt` may make `a.txt~` or `.a.txt.swp`, but nothing that starts with a double-click, and no file that another program could take for its own.
- **Rules go by paths.** So a folder with something more closed in it can't be moved, a link that an app makes can't lead out of what it may read, and a closed folder is also closed where a link leads to it.
- **Folders in Home that show before any answer** are the usual seven (`USUAL` in `fs.rs`) and what the owner calls them. All others show once they have an answer.
- **Locks are passed on,** so an app in a room and one outside can share a database.

## Internet

`crates/room-net` is the other end of the room's only network card, a TUN device. It has a name server and a small TCP and UDP of its own. Each connection of the app ends there, and goes on as an ordinary socket of the owner.

- **A name is asked before it goes out,** because the name itself can carry something. What goes to the real name server is a new question with the same name.
- **A connection waits** while its question is open. After a no, the network is unreachable and names aren't found.
- **At home or not** is what the kernel's routes say at that moment. This computer itself can't be reached, nor what Tailscale answers on it.
- **When an answer changes,** connections without a yes end.
- **A number shows as a name** if the app has looked it up in this run. Otherwise the question says that it is only a number.

## Other programs

- **What came with the app** is held by a seccomp filter for `execve` and `execveat` (`services/room/src/programs/`). The list in the properties comes from there. **That is for the owner to see, and no wall:** another thread can change the path after Doma has read it. The wall is the room, in which every program can do only what the app can. What has a no isn't in the room from the next start on.
- **The program must still be waiting** before and after `doma-room` reads the path or, for a question, the arguments. [Protected files](PROTECTED_FILES.md#apps-in-rooms) allows this read only in the right room. If Linux refuses the read with `EPERM`, the room writes once to the journal which read failed, the process and thread numbers and the error. The guard records its first refusal for that room too. Neither writes the path or arguments.
- **Programs from outside** aren't in the room. In its `PATH`, a link to `doma-outside` has the name of each. After a yes, the program and what it needs are mounted into the running room, and `doma-outside` becomes it. So pipes, signals and the exit status are as usual. An app can put libraries of its own into `LD_LIBRARY_PATH`, even another glibc. So `doma-outside` finds its libraries with `DT_RPATH`, which counts before that (`nix/archives/runtime.sh`). What can't work in a room has no link, such as `sudo`, `systemctl`, `nix` and `flatpak` (`outside/folder.rs`). Many apps look whether one of these is there, and take another way if it isn't.
- **Links and files for other apps** (`outside/links.rs`) go through `xdg-open`, `gio` and `gtk-launch`, which are Doma's in there. A yes counts for a pair of apps. If the other app is a terminal, or the file could start something, it counts only for this link or file. The other app gets the very file that this one sees, and none that only has its name, because an app can make a view of the disk of its own. The session manager then opens the other app outside, in a room of its own if it has one.
- **The portal offers no `OpenURI`,** and nobody should add `AppChooser` to Doma's backend: xdg-desktop-portal would then open links in the browser without a question.

## Screen, clipboard, sound and X11

- **Windows** come through a `doma-app-proxy` for each room, which also survives a [new desktop](ARCHITECTURE.md#replacing-the-desktop-in-place). It connects with `wp_security_context_v1`, so the compositor knows which app it is and offers it only the protocols on a list.
- **The clipboard** is held back by the compositor (`compositor/src/protocols/paste.rs`). An app gets it right after a key for pasting. If somebody has just clicked in the app, as in a menu with **Paste**, it is a question. In every other case the app gets nothing. What is dragged over a window can be looked at after half a second.
- **A new window of a room doesn't take the keyboard** from somebody who is typing in another app. Otherwise it would get the rest of a password.
- **The file dialog** gives the app what the owner picks, to read and to change, and that answer stays. For an app in a room it takes no answer for a moment, and it can't lead to a name with a dot in front.
- **The screen** goes through the portal's window for sharing, with a box that allows it for good. If the right goes, a recording ends.
- **Sound** has a `pipewire-pulse` for each room. PipeWire shows such a client nothing until `doma-room` says what (`sound/guard.rs`): the loudspeakers and what is its own. Without a yes, the microphone hears silence. With **Ask**, the first recording is the question, and the app needn't start again.
- **The camera** goes through the portal and PipeWire, and a running app loses it at once. xdg-desktop-portal knows an app by its desktop file, and without one the portal refuses the camera.
- **X11 apps** get a server of their own, `xwayland-satellite`, in a sandbox. It starts with the first connection.

## The answers and the questions

**The answers that count are in `~/.local/state/doma/permissions/`,** one JSON file for each app and `.everywhere.json` for what counts for all. Older and newer versions of Doma read the same files: only add fields, with a default. The lasting ones are also in the profile, in [`permissions.toml`](PROFILES.md#what-each-app-may-do).

**Which copy wins** is written down in one place, at the top of `crates/permissions/src/files.rs`:

- **An app is only ever allowed what the files here say.** So an answer counts before the profile has it, and also if the profile service is gone.
- **Changed only here:** the profile gets it. The permission service tells the profile service, and nobody waits for that. The profile service also compares both when it starts.
- **Changed only in the profile:** what allows less always comes here. What allows more comes only if the change happened while the profile service ran, with **Get changes**, **Undo** or an edit by hand. A change that it finds at its start can come from an older Doma that went back in History, and then the answer from here goes back into the profile.
- **Changed in both:** the one that allows less.
- **Nothing known here,** as after a new installation or if somebody has deleted a file: what both agreed on last. The permission service takes that when it starts, so whatever is clicked after that is added to it. A file is only gone if its name leads nowhere: on Btrfs, one that is replaced right now can be missing in the list of its folder.
- **A file that is broken or gone** gives no app more and takes no refusal away, on either side. Of what is left in it, only what allows less counts.

The profile service (`services/profile-service/src/answers.rs`) reads the files of the apps and never writes one. It leaves what has to come here in `.arriving.json`, and the permission service takes that before it answers anybody. `.in-profile.json` is what both sides had when they last agreed. Every file is replaced whole, and a crash after any step can lose a yes that was on its way and never a no.

- **Only Control Panel and Explorer may change answers.** The service looks at the program behind each call (`caller.rs`). An app in a room can't reach it at all. A program without a room could write the files, as it could write everything of the owner.
- **Exactness decides:** the longest path, and the address that names it most exactly. Of two equal ones, the no.
- **The service runs only while an isolated app does,** and ends 10 seconds after the last one. If it crashes, the next one goes on with the apps that run.
- **Apps from before** (`before.rs`) keep their original home. At first sign-in the service checks the old Nix systems for a Doma from before isolation and lists the apps installed then in `.begun.json`, once. That list and an existing local `App.everything` from an older Doma keep the old behavior. No new answer sets that flag. Firefox still uses its existing profile. No files move between homes.
- **Allow everything** sends `AllowListed` so an older service will refuse an unfamiliar change instead of dropping isolation. The current service accepts the older message as the same eight levels. It checks old profile lines under the usual import rules. An accepted `everything = "yes"` fills missing answers with **Yes** without replacing explicit answers or granting the owner's home.
- **One question counts only for what it shows.** Two links, or two commands of one program, are two questions. Remembering **Open with Firefox** creates an `open-with` line, separate from the `program` line for starting a command. Older readers ignore the new field. How often an app may ask is in `patience.rs`, which the portal goes by, too.
- **The question is a layer of the desktop** called `ask`, which no app can make. The compositor draws it above everything, gives it all keys and clicks, and [darkens the rest](DESIGN.md#a-question-about-an-app).

## Flathub and downloaded files

Both get [a room](#the-room) whatever they are allowed, because their programs expect a system that NixOS isn't. [Architecture](ARCHITECTURE.md#apps-from-flathub-and-from-files) says how they get onto the disk.

- **Flathub:** `flatpak run` starts the app inside of the room, with everything open that Flatpak could deny (`services/profile-service/src/flathub.rs`). So two sandboxes lie inside each other, and only ours decides.
- **A file:** `crates/downloads` reads it in a process of its own, runs nothing of it and writes an entry for the Start menu. `doma-room` puts `nix/rooms/fhs.nix` around the app, a tree with `/usr` and `/lib64`, and the app's own files over that. An AppImage isn't mounted but unpacked.
- **An app with its own glibc,** as each app from a Debian repository, also has the loader for it at `/lib64`. That one looks where Debian has libraries, and after that in `/usr/lib`, where the room shows those of the usual Linux behind the app's. So the room takes `LD_LIBRARY_PATH` out of the command from the Start menu and leaves `/etc/ld.so.cache` away. Programs of nixpkgs, such as `bash`, have a list of their own beside their loader. With that variable, they would get the glibc of Debian and not start (`Tree::has_libc` in `services/room/src/bubble.rs`). A package with libraries but without a glibc keeps the variable, with the graphics drivers behind its own folders.
- **Debian packages** use the same room as downloaded files. Their ID is `download.debian.<32 digits>`. [The catalog](../crates/debian/src/sources.rs) derives the digits from the repository and package name. For a publisher that includes the address, suite, component and checksum of the signing key. Opening an identical file by hand never gives it that app's room.
- **One app and all of its dependencies** go into one private folder. [The helper](../crates/downloads/src/debian.rs) compares each package and version with the signed list, takes launchers only from the selected app and makes links after the last package is unpacked. It runs no package scripts. To change versions, the profile service takes the same lock as the room and exchanges the old and new folders in one step. If the app is open, the old version stays.
- **The entry decides nothing.** Its words come from a stranger, so they are cut and cleaned (`entry.rs`). Only entries in Doma's own two folders can have an ID that begins with `flathub.` or `download.`.

## The VM

The owner decided that [crosvm](https://crosvm.dev/) runs it, that it starts in less than a second and that it is gone afterwards.

- **`doma-vm open FILE`** (`services/vm`) unpacks the app into a folder that goes with it, starts the machine and ends when the app has. `crates/vm` puts the command together, and `nix/vm-guest` has what the machine is made of: the kernel of nixpkgs, crosvm, and the program that shows the windows. It comes with the system, takes about 92 MB and runs only while an app is open in it.
- **Two walls.** Whoever gets out of the machine is in crosvm, and that runs without root in bubblewrap, with nothing of the owner, no network and a sandbox of its own for each device. **Nothing of the owner may ever be added to `crates/vm/src/machine.rs`.**
- **What the machine sees** is the unpacked app and its own part of the Nix store, both only for reading. Everything else in there is memory. `doma-vm-init` is its first program, and turns it off when the app has ended.
- **Windows** come through a `doma-app-proxy --room` like those of a room. The compositor writes *(VM)* behind their titles.
- **Internet:** a cable leads into a network namespace that leads nowhere, and `crates/room-net` reads what comes out of it. It lets everything on the internet through, and nothing at home or on this computer.
- **At most 4 GB of memory and 4 processors.** The computer gives only what the machine uses. One that hasn't started its app after 20 seconds is ended.

## What the prototype had to answer

These questions were open on 28 December 2026. They were answered while the parts were built, on the owner's PC.

| Question | What was found | How it was tried |
| --- | --- | --- |
| `fanotify` or FUSE? | FUSE. Reading from memory takes about one and a half times as long, and [going through many small files](PERFORMANCE.md#what-a-room-costs) five to twelve times | Real mounts, in `crates/room-files/tests` and by hand |
| What do apps do while they wait? | GIMP goes on after 20 seconds. Only the thread that opened the file stands still. A signal that kills the app ends the wait | GIMP on a virtual screen, and `a_killed_app_ends_while_it_waits` |
| And after a no? | They show the usual message for a file without rights. After an empty list, `rsync --delete` deleted, so a list is now an error | Programs from the command line, with `examples/try.rs` |
| Can an app learn names without opening files? | Only by guessing the whole path. Then it sees what `ls -l` shows | `a_name_says_how_large_and_how_old_it_is` |
| Do Firefox and an Electron app run in the room, with their own sandbox? | Yes, both whole. Firefox 162 has its content sandbox at level 6. VSCodium 1.143 and GIMP 3.2 open and work, too | On a virtual screen, with the programs of nixpkgs |
| Can a program be held before it starts? | Yes, with a seccomp listener and without root. 1,000 starts take 0.85 instead of 0.72 seconds | `services/room/tests/programs.rs`, also with programs that lie |
| How is a program from outside asked for? | With a stand-in for each name, which becomes the program after a yes | `services/room/tests/outside.rs` and `whole.rs` |
| How does Cargo in a room reach the build server? | Over a line of its own, `build.sock`. Each build gets a process outside, `doma-build-server for-room`, which takes no path and no address from the room | `services/room/tests/builds.rs` and `services/build-server/tests/room.rs` |
| Does a game run? | SuperTux does, through an X server of its own | On a virtual screen |
| How quickly does crosvm open a real app? | The app starts after 0.57 seconds at best, and its window comes [after 1.5 to 12](PERFORMANCE.md#what-the-vm-costs) | Two AppImages and a `.deb` on a virtual screen, and `services/vm/tests/machine.rs` |
| Where are the answers kept? | In Doma's own state, and since 29 December 2026 also in the profile | `services/profile-service/src/answers.rs`, with a crash after each step |

## What was left out

- **Finding devices by mDNS** and other broadcasts. Only the number of a name like `printer.local` is answered.
- **Connections from outside into a room.**
- **Keys that work everywhere** (`GlobalShortcuts`). Doma's portal has none for any app.
- **A question for an app that opens `/dev/video0` itself.** It needs **Camera** on **Yes** from the start.
- **Programs for 32 bits, `ptrace` and gamepads.**
- **Signs in the tray of apps that want a name such as `org.kde.StatusNotifierItem-2-1`** on the bus, as those made with Qt do.
- **Sound and the graphics card in the VM,** and files that go in or out.
- **Notices about changes** (inotify) that other programs make in the owner's folders.
- **A sign in the tray** while an app uses the camera or the microphone.
- **What Flathub says about an app** sets only one row of its first window: no internet, if it needs none.
- **Taking a camera away** from an app that has opened `/dev/video0` itself. A balloon says that it still has it.
- **Clearing up after a room that is killed while it starts.** In those few milliseconds, its sound or X server can stay behind, without any rights.
- **Newer versions of downloaded files.** Another file is another app, because its ID has the hash of the file.
- **Clearing up:** the home folder of an app stays when the app is removed, except for one that came as a Debian package or a file. The answers stay in both cases. Its `.cache` is in there and survives restarts, unlike `~/.cache`.
- **The tab History** in the properties. It belongs to [a later plan](FILE_HISTORY.md).

## If you change something

- **Read the tests of the attackers first:** `attacks.rs` and `tries.rs` in `crates/room-files/tests`, where an app does things at random, `attacks.rs` in `services/permissions/tests` and `sockets.rs` in `services/room/tests`. A new hole gets a test there. [Security](SECURITY.md#what-an-app-could-try) has the list in words.
- **Whatever goes into a room is a way out of it.** A new file, socket or name on the bus belongs into `nobody_gets_out` in `services/room/tests/rooms.rs`, which has a program that tries.
- **Ask before anything leaves,** and never say with an error that the owner refused the internet.
- **No timer while nobody asks.** A room at rest wakes nothing up.
- **To try one part by hand,** without a room around it: `cargo run -p doma-room-net --example room -- curl https://example.org` asks in the terminal, and `crates/room-files/examples/try.rs` runs a command with a made-up Home.
- **The machine alone** starts with `DOMA_VM_GUEST=$(nix build --no-link --print-out-paths .#vm-guest) cargo test -p doma-vm-app --test machine`.
- **`vm-rooms` is the test on a whole system,** with one app, one yes and one no. [Status](STATUS.md#apps-that-ask) says what it has shown, and what it leaves out. The update that brings isolation is in `services/permissions/tests/service.rs`. [AGENTS.md](../AGENTS.md) says which tests each folder has.
