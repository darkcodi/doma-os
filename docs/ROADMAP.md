# Roadmap

What gets built, in what order, and how we know each step is done. The milestones have an order and no dates. [Status](STATUS.md) says how far each of them is.

## Why this order

1. **The design comes before any code.** The look and feel decide what the toolkit has to draw. So nothing about [the look](DESIGN.md#the-approved-design) goes into the code before the owner has approved a picture of it that clicks.
2. **Then comes the core idea.** Doma stands or falls with a click in a window that becomes the right line in a profile. That needs only a virtual screen, so Explorer is built before the greeter. A greeter needs a system to sign in to, and there isn't one yet.
3. **The way of working is next.** The test harness grows with the first window. Once two agents can work side by side without colliding, everything after that can be split up.
4. **What runs in a VM comes before what needs real hardware.** Agents can build and test it without a person at the keyboard. Sharing belongs here: it runs in VMs from start to finish.
5. **Installation comes after all of that.** It needs everything else: a reviewed export, hardware support and secrets.
6. **Then Doma has to reach people.** Whoever is curious today would need a USB drive and a program to write it. A demo in the browser and an app that you download and open take that away. With them comes the first public release.
7. **Loose ends come last.** M10 gathers what the other milestones left open, so that nothing gets lost.
8. **Fast changes don't wait for that.** M11 to M13 need nothing from M9 or M10. The prototype of the app layer can begin at once.

```mermaid
flowchart LR
    M0["M0<br/>Design and<br/>foundations"] --> M1["M1<br/>One window"]
    M1 --> M2["M2<br/>One regression"]
    M2 --> M3["M3<br/>Two agents"]
    M3 --> M4["M4<br/>First boot"]
    M4 --> M5["M5<br/>Clicks become<br/>a commit"]
    M5 --> M6["M6<br/>A desktop<br/>from a link"]
    M5 --> M7["M7<br/>Real hardware"]
    M6 --> M8["M8<br/>New laptop,<br/>same desktop"]
    M7 --> M8
    M8 --> M9["M9<br/>One click<br/>to Doma"]
    M9 --> M10["M10<br/>Loose ends"]
    M8 --> M11["M11<br/>Apps without<br/>a build"]
    M11 --> M12["M12<br/>One system<br/>for everybody"]
    M11 --> M13["M13<br/>Apps that ask"]
```

M6 and M7 can be built in either order. Only previews on the graphics card and the repeat of test 18 need both. When there isn't time for both, M6 goes first, because opening a desktop from a link is the headline feature.

## At a glance

| Milestone | What exists afterwards | What you can do with it |
| --- | --- | --- |
| [M0: Design and foundations](#m0-design-and-foundations) | An approved design, and a repository that is ready for code | Click through the design |
| [M1: One window](#m1-one-window) | Explorer, on a virtual screen, writing to a profile | See the core idea work |
| [M2: One regression](#m2-one-regression) | The loop from a failing case to a commit | Let an agent fix a bug from start to finish |
| [M3: Two agents](#m3-two-agents) | Isolated sessions and a check of the combined result | Split the work |
| [M4: First boot](#m4-first-boot) | Doma as a system in a VM, with a greeter and kept folders | Sign in to Doma |
| [M5: Clicks become a commit](#m5-clicks-become-a-commit) | Taskbar, Your changes, Control Panel, Software, History and activation | Record the first demo |
| [M6: A desktop from a link](#m6-a-desktop-from-a-link) | Opening, trying, saving, using and sharing profiles | Let other people try it in a VM |
| [M7: Real hardware](#m7-real-hardware) | Support for the owner's PC and laptop, lock screen, updates and secrets | Use Doma every day |
| [M8: New laptop, same desktop](#m8-new-laptop-same-desktop) | Installer, bootable images and a complete move | Give Doma to anyone, or move to a new computer |
| [M9: One click to Doma](#m9-one-click-to-doma) | A demo in the browser, an app for other Linux systems that starts Doma, and the first public release | Try Doma without a USB drive or a terminal |
| [M10: Loose ends](#m10-loose-ends) | Everything the other milestones left open | Rely on Doma, without a list of exceptions |
| [M11: Apps without a build](#m11-apps-without-a-build) | The app layer, beside the system | Install an app and open it seconds later |
| [M12: One system for everybody](#m12-one-system-for-everybody) | A finished base system, and services and settings that need no build | Change anything without waiting for Nix |
| [M13: Apps that ask](#m13-apps-that-ask) | Isolated apps, from more than one source | Try an app from the internet without giving it your files |

## What gets built after what

| Order | Component | First version | Later |
| --- | --- | --- | --- |
| 1 | Design, as a picture that clicks | M0: approved by the owner | |
| 2 | Profile library and service, `doma profile` | M1: read, check and edit one file | M2: inherited folders, several files, several computers, snapshots. M6: bundles and links |
| 3 | Compositor | M1: headless, with windows and menus | M3: nested in a window. M4: on a display, in a VM. M7: real graphics cards, several displays, sleep |
| 4 | Toolkit | M1: window, text, list and menu, with state that can be saved | M4: text fields. M5: forms and a diff view. M7: drag and drop. M10: middle-click paste, screen readers |
| 5 | `doma screen` | M1 | M3: one sandbox per task. M10: one live window, and the controls of third-party apps |
| 6 | Explorer | M1: one window with **Keep after restart** | M2: inherited state. M4: moves real files, and lists what was cleared away. M6: **Include in repository**. M7: **Encrypted**, everyday file work |
| 7 | `doma dev`, `doma test` and `doma replay` | M2: on a virtual screen | M3: a check of the combined tree. M4: in a VM. M6: from a link |
| 8 | NixOS modules and VM image | M4 | M5: apps and services |
| 9 | Session manager, login service, greeter | M4: sign in and start the session | M5: the greeter shows your wallpaper. M7: replaces the desktop in place |
| 10 | Welcome window | M4: **Start fresh** | M6: **Open a profile** |
| 11 | Folder helper | M4 | |
| 12 | Taskbar and Your changes | M5 | M7: network, sound, battery, **Get changes** |
| 13 | Search | M5: apps, open windows and settings | M7: files, sums, and commands in menus |
| 14 | Control Panel | M5: wallpaper, shortcuts, services, storage and Git | M7: displays, Wi-Fi, Bluetooth, computers. M10: hours of the night light, locking after a while |
| 15 | Activation helper, confirmation prompt | M5 | M7: updates |
| 16 | Software | M5: Try, Install, Remove | M7: asks which computers should have an app |
| 17 | History | M5: settings, apps and services | M7: versions of the desktop itself |
| 18 | Sources, preview VM, Share | M6 | M7: previews use the graphics card. M8: bootable images, and other files for a complete move. M10: installing apps in a preview |
| 19 | Lock screen, notifications | M7 | M10: locks after a while |
| 20 | App proxy | M7 | |
| 21 | Updates, secrets | M7 | |
| 22 | Installer and images | M8 | M9: images of an official release |
| 23 | App that starts Doma from another Linux | M9 | Later: Windows |

## The milestones

A milestone is done when its checks pass. Numbers refer to the [acceptance tests](TESTING.md#acceptance-tests), which stay in the suite from then on.

### M0: Design and foundations

**Goal:** a design the owner has approved, and a repository where the first window can be built.

1. **The design.** Done: the owner approved [the present one](../design/README.md) on 26 December 2026. It replaced an earlier design, and what the apps do stayed the same.
2. Set up the pinned Nix development environment and the [Cargo workspace](ARCHITECTURE.md#where-the-code-goes).
3. One command that checks everything, on your own computer.
4. Try out [the toolkit's libraries](DECISIONS.md#what-the-toolkit-is-built-from), with one window in a headless compositor, and measure what they cost.
5. Write `AGENTS.md`: which commands and tests belong to which component.
6. Add an example profile, `profiles/amber`.

**Done when** the owner has approved the design, a fresh clone passes its check with one command, and the trial has confirmed the libraries.

### M1: One window

**Goal:** a click in a real window changes a real profile.

1. Profile library and service: read, check and edit `doma.toml`, also from the command line with `doma profile`.
2. Compositor: headless, with one display, windows, menus, and a virtual pointer and keyboard.
3. Toolkit: window, text, list and menu, with a name for every control and state that can be saved.
4. `doma screen`: create, run, tree, click, wait, capture, diff and stats.
5. Explorer: list a folder and offer **Keep after restart**.

**Done when** this works on a virtual screen with a temporary home: open Explorer, right-click the Sample folder, choose **Keep after restart**, and the test profile gains exactly one rule. Test 24 passes for that window: at rest, it [costs nothing](PERFORMANCE.md).

**Keep it small.** Compositor and toolkit start from nothing, so this is the longest step on the way to a boot. Build only what this one window needs. The profile library depends on neither and can be written at the same time.

**Not yet:** the click only writes the rule. Files start moving in M4.

### M2: One regression

**Goal:** an agent takes a bug from a failing case to a verified commit.

1. Folder inheritance, in the profile library and in Explorer.
2. Snapshots, including profiles made of several files or for [several computers](PROFILES.md#several-computers).
3. [Cases and fixtures](TESTING.md#cases-and-fixtures), and `doma test` on a virtual screen.
4. `doma dev start`, `inspect` and `watch`, with a worktree for every task.
5. `doma dev check` and `commit`.
6. `doma replay`.

**Done when** this works from a clean profile: open Sample, select its Projects subfolder, and Explorer shows that it is kept with its parent, without a second rule. Restart only Explorer, replay the case and commit the fix together with its test. Tests 10, 11 and 13 pass.

### M3: Two agents

**Goal:** work can be split without collisions.

1. A home, compositor and sandbox for every task.
2. One limit for compilers, linkers and VMs across all tasks.
3. Watching, pausing and taking over a screen, in a window on your own desktop.
4. A check of the combined tree before merging.
5. An optional MCP adapter for `doma screen`.

**Done when** two agents make independent edits at the same time and the combined result is tested before it merges. Tests 1, 6 and 12 pass.

### M4: First boot

**Goal:** Doma starts as an operating system and keeps what you tell it to keep.

1. NixOS modules that read the profile.
2. A VM image with a clean root, a persistent volume and one account.
3. `doma test` in a VM.
4. Session manager and login service. The session manager owns the [sockets that apps connect to](ARCHITECTURE.md#replacing-the-desktop-in-place).
5. Greeter and welcome window: sign in, choose **Start fresh**, and the session opens Explorer.
6. Folder helper: **Keep after restart** moves real files. Explorer lists what was cleared away.

**Done when** tests 2 and 16 pass.

### M5: Clicks become a commit

**Goal:** everything in the README's example works in a VM.

1. Taskbar, Start menu and Search.
2. Control Panel: wallpaper and shortcuts, without a build. Services, storage and Git.
3. Activation: build, ask and switch, with the confirmation prompt.
4. Going back from the boot menu, and by itself when the greeter doesn't start.
5. Software: Try, Install and Remove, with a catalog of apps.
6. Your changes: review the diff, commit, connect a repository and push.
7. [History](DESIGN.md#history): go to any version and return while the desktop is running.

**Done when** you install Blender, assign `Super + B`, change the wallpaper, commit all three and push, and a clean VM rebuilds that desktop. Tests 3, 14, 15, 22, 25 and 26 pass, 13 passes again with more than one app, and 24 for the whole desktop.

### M6: A desktop from a link

**Goal:** someone else can open your desktop.

1. **System Properties → Advanced**: open a file, folder, bundle, repository or link, pinned to a snapshot. `doma test` opens links too.
2. **Include in repository**, in Explorer and with `doma include`.
3. **Try**, in a VM, with everything a preview [can reach](SECURITY.md#what-each-step-can-reach).
4. **Save Profile As…**
5. **Use on This Machine**, forks of Doma included.
6. **Share**: review the setup and the included files, publish them or save a bundle, and **Copy Link**.

**Done when** tests 5, 7, 18, 19 and 27 pass.

### M7: Real hardware

**Goal:** the owner can use Doma as their only desktop, first on their PC and then on their laptop.

1. A manual installation on the [owner's PC](DECISIONS.md#the-first-computers), with every step written down. The installer takes over in M8.
2. Graphics, several displays, sleep and hotplug. Previews use the graphics card.
3. Wi-Fi, Bluetooth, sound and brightness.
4. Lock screen and notifications.
5. [Windows](DESIGN.md#windows) that maximize, minimize and stay where they were.
6. X11 apps, and everything else [third-party apps expect](ARCHITECTURE.md#third-party-apps) from a desktop.
7. Everyday file work in Explorer: copy, move, rename, trash and removable drives.
8. Doma Update: security fixes and tested new versions.
9. App proxy: the desktop is [replaced in place](ARCHITECTURE.md#replacing-the-desktop-in-place), also from History, and every window stays open.
10. [Secrets](SECURITY.md#secrets): **Encrypted** files and passwords, letting in a new computer with **Allow**, and the recovery key.
11. All of it again on the ThinkPad T460s, plus battery, lid and docking.
12. One profile for both: asking which computers an app is for, **Only on this computer**, and [**Get changes**](ARCHITECTURE.md#getting-changes-from-your-other-computers).

**Done when** tests 4, 17, 21, 23, 29 and 30 pass, 18 passes again with real secrets, and the checks for graphics, sleep, hotplug, lock and the [performance budgets](PERFORMANCE.md#budgets) pass on both computers.

### M8: New laptop, same desktop

**Goal:** anyone can put Doma on a computer.

1. Installer: checks, partition plan, encryption, hardware settings, account and fresh keys. It starts from the drive or from your own repository.
2. Fully offline image.
3. Lightweight image.
4. Other files in a bundle or an image, encrypted, up to a [complete move](SHARING.md#moving-to-a-new-computer) to another computer.
5. **Write to USB**

**Done when** tests 8, 9, 20 and 28 pass, and 18 passes for images too.

### M9: One click to Doma

**Goal:** somebody who has never seen Doma gets from its page to a running desktop, without a USB drive, a program to write one, or a terminal.

You find Doma on GitHub and click on the demo. A desktop opens in the browser tab, and you look around in it. You like it and click on **Install Doma** there, which downloads a small app for the system you have. You open the app. It has one button, **Try Doma**. It fetches the image, asks for your password once, closes your programs and starts Doma from memory. If you like it, you choose **Install Doma** there. If you don't, you restart, and your computer is as it was.

1. The demo in a browser tab: a picture of the desktop that clicks, on GitHub Pages, with an **Install Doma** icon on it. It is made of Doma's own windows and compiled from Rust, because the [repository has no JavaScript](../AGENTS.md#rules-of-the-owner). How that works is still open. It says that it is a picture of Doma and not the system itself. Whoever comes from a system without an app reads what there is instead. The real Doma in a tab stays an [experiment](BROWSER_PREVIEW.md).
2. What you set up in the demo comes along: the apps, the shortcuts and the wallpaper. The demo makes a profile of it, and Doma starts with that. It is [reviewed like anybody's profile](SHARING.md) before it runs.
3. A clickable mock of the app and of the icon in the demo. The owner approves both before anyone writes code for them.
4. The app for Linux, as a `.deb` and an `.rpm`. It stays small, because it downloads the image. Before that, it looks at memory, free space, UEFI and Secure Boot. What is wrong comes in plain words, with a button that restarts into the firmware settings.
5. The download from GitHub. The image fits into one file, which [has to be under 2 GiB](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases). It goes on after a break. A signature proves that the image is Doma's before any of it runs.
6. The switch to Doma, [as the script on the image does it](INSTALLER.md#without-a-usb-drive).
7. **Write to USB** in the same app, for computers with too little memory and as a way to repair one.
8. The first public release, with a tag, so that a review can tell it from a fork. Its images have full compression. The ISO should stay under 2 GiB, so that it is one download for those who write their own drive. Done on 25 December 2026, with [0.1.0](https://github.com/darkcodi/doma-os/releases/tag/v0.1.0).

**Done when** the demo opens from the README in a browser tab, an app that somebody installed there is in the Doma that starts, a fresh Ubuntu and a fresh Fedora with 8 GB of memory get from a double-click to an installed Doma without a terminal, the app refuses an image that was changed, and the same works on the owner's ThinkPad.

### M10: Loose ends

**Goal:** nothing is missing that these docs promise, and Doma has shown that it works outside of virtual machines and stand-ins. What needs the owner's two computers belongs to [M7](#m7-real-hardware).

New features:

1. Showing an agent [one live window](SECURITY.md#showing-an-agent-one-live-window), read-only. That takes a broker between the desktop and the agent's sandbox. The time limit and the separate consent for the names and values of controls belong there too.
2. Reading the controls of third-party apps, so that an agent can press a button in Firefox by its name. The other way round, screen readers can read Doma's own controls.
3. [When nobody is there](ARCHITECTURE.md#when-nobody-is-there), a picture comes, the session locks, displays switch off and the computer sleeps, but not while a video plays. [Display Properties and Power Options](DESIGN.md#when-nobody-is-there) change the times or turn them off. It works on virtual screens, and a real laptop still has to show that it does there.
4. Installing apps inside a preview.

Smaller gaps:

5. Control Panel changes the hours of the night light.
6. Middle-click paste in Doma's own text fields.
7. Dragging between X11 and Wayland apps, and dropping text and pictures from other apps onto Explorer.

Proof outside of virtual machines and stand-ins:

8. Pushing, sharing and **Get changes** with a real Git host, and updates from the real internet.
9. A build for ARM processors (`aarch64-linux`).
10. The [acceptance tests](STATUS.md#the-acceptance-tests) that pass only in part.

**Done when** every acceptance test passes in full, an agent sees the one window it was given until the time is up and nothing else, and a second computer opens a profile from a real Git host and reviews its build as an official release.

### M11: Apps without a build

**Goal:** installing an app takes as long as its download. [Fast changes](FAST_CHANGES.md#1-apps-get-a-layer-of-their-own) describes how.

1. A prototype of the app layer, on a virtual screen. It measures the time from the click on **Install** to the app's window, before and after.
2. The app layer in the profile service, for installing, removing and updating, with History and the clean start. An app is there at once.
3. [An entry in the boot menu for each commit](FAST_CHANGES.md#a-commit-is-an-entry-in-the-boot-menu), with its system, its apps and its settings.
4. Previews, images and the installer take the apps from there.
5. Apps that need a part of the system, such as Steam, still go through a build. Software says so before.

**Done when** the [first step](FAST_CHANGES.md#1-apps-get-a-layer-of-their-own) is.

### M12: One system for everybody

**Goal:** Nix no longer works out a system on your computer.

1. All services are in every system, and [a switch turns them on or off](FAST_CHANGES.md#2-services-become-plain-switches).
2. The remaining settings are [read at the start](FAST_CHANGES.md#3-settings-are-read-at-the-start).
3. Each release brings one finished base system, with a choice of two kernels.
4. The owner decides [whether Doma still needs NixOS](FAST_CHANGES.md#4-does-doma-still-need-nixos).

**Done when** two computers with different settings run the same base system, and no setting in Control Panel needs a build.

### M13: Apps that ask

**Goal:** an app reads your files only after you allowed it. [App isolation](APP_ISOLATION.md) describes how. The sources and the order are settled, and the way it works is [proposed](DECISIONS.md#filled-in-by-these-docs).

1. A prototype of the question at the first touch, with a browser, GIMP and a game.
2. Pictures of the question, for the owner to choose from.
3. Apps from Flathub and downloaded files in Software, isolated from the first day.
4. Isolation for apps from nixpkgs.

**Done when** an app that looks into a folder by itself has to wait for the owner's answer, a no holds after a restart, and an app that was allowed everything works as it does today.

## Later

- Letting an agent control the live desktop
- Opening a shared desktop [in a browser](BROWSER_PREVIEW.md)
- Installing over the network with [nixos-anywhere](https://github.com/nix-community/nixos-anywhere)
- Knowing for each app which folders it needs, so that installing it can keep them
- Tiling windows
- Starting Doma from Windows with an app like the one for Linux
- Secure Boot with a key of its own for each computer, made during the installation. Only installing still needs it turned off
- Getting Doma's first loader signed with the key that PCs trust from the factory, so that Doma starts and installs with Secure Boot on. That takes a [public review of the loader](https://github.com/rhboot/shim-review), a certificate and a safe place for Doma's own signing key
- More hardware, several people on one computer

## Where each promise is kept

| The README says | Built in | Proven by test |
| --- | --- | --- |
| Your clicks become a commit | M1, M5 | 3 |
| Rebuild from Git | M5 | 3 |
| Bad update? Pick an earlier version in History | M5, M7 | 22, 23 |
| If the update won't start at all, boot the last version that worked | M5 | 14, 15 |
| A clean start at every boot | M4 | 2, 16 |
| A desktop you can boot from a link | M6 | 5, 7 |
| Nothing on their machine has changed | M6 | 5, 19, 27 |
| Share the setup, keep your secrets | M6, M8 | 18 |
| New laptop. Same desktop | M8 | 8, 20 |
| Take everything along on a USB drive | M8 | 28 |
| One profile, all your computers | M2, M7 | 29 |
| Going offline? | M8 | 8 |
| Fast and quiet | M1, M5, M7 | 24, 25, 26 |
