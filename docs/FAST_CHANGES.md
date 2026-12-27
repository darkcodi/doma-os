# Fast changes

Installing an app should take as long as its download, and not longer. Today, every app goes through a [build](ARCHITECTURE.md#what-goes-through-a-build) of the whole system. This page is the plan to change that, in four steps. The owner agreed to it on 27 December 2026.

**None of it is built yet.** The steps are settled. How each of them works inside is [proposed](DECISIONS.md#filled-in-by-these-docs), and a prototype may show a better way. Only the last step is still [open](DECISIONS.md#open).

## What is slow

Before a build, Nix works out what the system consists of. It reads the whole configuration for that, even if a single app is new. These numbers are from 27 December 2026:

| What | Processor time | Until it was done |
| --- | --- | --- |
| Nix works out a whole Doma system with 7 apps | 10.6 s | 17 s |
| The same with one more app | 9.4 s | 14 s |
| Nix works out one app by itself, Inkscape | 1.5 s | 2.6 s |

- **One more app changes 13 small build steps** out of about 10,900.
- **The computer was busy** with other work, so the processor time says more than the right column.
- **Building and activating come on top.** Nobody has measured the whole way from **Install** to an app that runs.

It was measured with Nix 2.36.1 in the container of `tests/nix.sh`, with the profile in `nix/checks/folders/amber`.

## The four steps

```mermaid
flowchart LR
    apps["1. Apps get<br/>a layer of their own"] --> services["2. Services become<br/>plain switches"]
    services --> settings["3. Settings are read<br/>at the start"]
    settings --> decide{"4. Does Doma<br/>still need NixOS?"}
```

The first three are worth doing whatever comes out of the fourth. Each moves something out of the build, and each is also needed before Doma could do without NixOS.

### 1. Apps get a layer of their own

The apps leave the system and get a place beside it, the **app layer**.

1. **Install** writes the app into `doma.toml`, as it does today. `flake.lock` still says which version that is. So the profile, its format and other computers don't notice anything.
2. Doma asks Nix about the apps only, and Nix downloads and checks them.
3. Doma puts links to all programs, menu entries and icons into one new folder, the **app set**.
4. One link points to the current app set. Doma moves it, and the app is there at once, without **Activate**. Moving it back is the undo.

If another program asks for an app, [the prompt](SECURITY.md#no-passwords-after-sign-in) still comes first.

What helps:

- **Try** already [gets a single app](DESIGN.md#software) without building a system (`services/profile-service/src/others/try_app.rs`).
- Every part of Doma finds apps through `PATH` and `XDG_DATA_DIRS`. The app layer is one more folder in there.
- No part of it needs root. Everyone may have Nix fetch what a trusted cache has signed.

What has to come along:

| What | Why |
| --- | --- |
| Lists of file types and icons | NixOS makes them for the whole system. Without them, no file opens in the new app |
| [History](DESIGN.md#history) and the [menu before the start](DESIGN.md#before-the-start) | A version has its app set, too, see [below](#a-commit-is-an-entry-in-the-boot-menu) |
| The clean start and clearing away | The link has to survive a restart, and Nix must not delete apps that it points to |
| [Previews](ARCHITECTURE.md#trying-another-desktop), images and the installer | They take the apps out of the system today |
| Apps that need a part of the system | Steam, and whatever brings a service, a driver rule or a question for the administrator. They still go through a build, and Software says so before |

#### A commit is an entry in the boot menu

Installing an app is a change, and so is removing one or choosing another wallpaper. **Your changes** collects them. Each commit you make there becomes one entry in the boot menu, however many changes it holds.

An entry stands for the whole version: its system, its apps and its settings. Starting it leads to the same place as [going there in History](ARCHITECTURE.md#going-back-and-forth), with the same exceptions: your files, the folders you keep, hardware settings and secrets [stay as they are](DESIGN.md#history).

Until now, the boot menu has had an entry for each system, and settings such as the wallpaper stay as they are when you start an earlier one. So this is new:

- **An entry names a commit,** and with it a system and an app set. Many commits share one system, and then also its kernel, so another entry takes hardly any space on the partition.
- **The settings of the commit are put in place** before anyone signs in.

These details are [proposed](DECISIONS.md#filled-in-by-these-docs):

- **Changes that aren't committed have one entry of their own,** at the top, for as long as there are any. That is how you left the computer, and a start without a choice goes there. If you start another entry, they become a version of their own first, as in History.
- **A commit stays in the menu** as long as its system and its apps are on the disk, which is 7 days unless you change it.
- **If the settings can't be put in place,** the system and the apps of that version start all the same, and Doma says what is missing. A damaged profile must not keep a computer from starting.

**Later:** a catalog that knows the place of every app in advance would save the remaining 1.5 seconds. The package list that nixpkgs publishes doesn't have these places, so Doma would have to make the catalog for each version of nixpkgs. Several versions of one app side by side need a list of old versions as well, and a test whether old apps run with newer graphics drivers.

**Done when** an app that is already on the disk can be opened 3 seconds after the click on **Install** ([proposed](DECISIONS.md#filled-in-by-these-docs)), a power cut at any moment leaves either the old or the new app set, each commit starts from the boot menu with its own apps and settings, and a second computer gets exactly the same apps from the commit.

### 2. Services become plain switches

A profile has five switches that go through a build: `bluetooth`, `printing`, `remote-sign-in`, `tailscale` and `tailscale-incoming`. In this step, every system has all of these services, and a switch only turns them on or off.

- **Off means off.** A service that is off doesn't run, doesn't wake up and opens no port. That has to hold from the first moment of a start, also for remote sign-in.
- **The profile still decides.** The computer reads the switches at every start.
- **The price is space on the disk.** Nobody has measured how much.

**Done when** each switch works within a second and without a build, a restart keeps it, and a test finds no process and no open port of a service that is off.

### 3. Settings are read at the start

What is left are settings that are built into the system: the computer's name, the account, the language, the keyboard, open ports, DNS, the proxy, certificates, package caches, and the drivers for the disk and the display. In this step, the computer reads them when it starts, or at once when they change.

Then the system is the same for everybody. It can be built **once for each release**, with a choice of two kernels, and every computer downloads the finished one. This is the **base system**. Nix no longer works out a system on your computer.

This is the hardest of the three:

- **The keyboard is needed before the disk is open,** because the passphrase is typed with it. So that setting has to be where [anybody can read it](SECURITY.md#what-anybody-can-read).
- **The base system has the drivers for all computers,** so it is larger.
- **A Doma build of your own,** such as a fork or a folder, still has to be built.

**Done when** two computers with different settings run the same base system, and a change of any setting above takes effect without a build.

### 4. Does Doma still need NixOS?

After step 3, NixOS only makes the base system, on the computer of whoever releases Doma. Whether something of Doma's own replaces it is a decision for then. Packages would still come from nixpkgs. Building and patching all of them ourselves isn't planned.

**Reasons to replace it:**

- Doma should offer many parts of the system one by one, such as Docker, VirtualBox or special drivers. A finished base system would have to include them all.
- NixOS keeps something from working that Doma needs.
- Forks should be as fast as a release.

If none of these is true by then, NixOS stays, because nobody would see a difference.

## What Doma would have to write

| Part | Today |
| --- | --- |
| Boot menu, greeter, session, kept folders, clean start | Doma's own |
| Installer, versions and going back | Doma's own, with tools of NixOS below |
| The small system that opens the disk | NixOS |
| Accounts, rules for signing in, `/etc`, the firewall | NixOS |
| Services | NixOS, for most of them. Of the 201 units in the measured system, 34 are Doma's |
| Drivers, firmware, graphics | NixOS |
| Switching a system while it runs | NixOS switches, and the activation helper drives it |
| Bootable images, previews, machines for tests | NixOS |
| A catalog of nixpkgs | Nobody. A server would still need Nix to make one |

| For | Against |
| --- | --- |
| Every change of the system is fast | Every mistake in starting, opening the disk, drivers and signing in is ours. The worst one is a computer that doesn't start |
| Parts of the system can be added one by one | NixOS has found its problems with unusual hardware over many years. Doma would have to find them again |
| Nearly everything is in Rust | How services are secured becomes our job. nixpkgs only patches the programs |
| Users lose little, because [a profile has no Nix code](DECISIONS.md#no-code-in-a-profile) anyway | It takes time away from what people can see |

The [tests in virtual machines](TESTING.md) describe how the system has to behave. They can check a replacement, too, once they run without NixOS.

## What else was considered

[Nami](https://github.com/shiolabs/nami) is a declarative package manager in Rust. It installs the finished packages of nixpkgs without running Nix, because its makers work out all of nixpkgs in advance and publish a signed catalog. In a container, version 0.47.0 installed a small app in about half a second and undid a change in 0.06 seconds.

| Way | Why not |
| --- | --- |
| Leave it as it is | Every app stays slow |
| Nami for the apps, on NixOS | A second configuration, a second lock file and a second service with full rights. Its first commit is from 30 November 2026, it calls itself alpha, and its catalog follows `nixos-unstable`, while Doma is on the stable release |
| [NamiOS](https://github.com/shiolabs/namios) as the base | It is a whole desktop system of its own, 12 days old when we looked, and Doma would depend on it |
| Replace NixOS at once | Steps 1 to 3 are needed for that anyway, and people notice step 1 the most |

Nami and NamiOS are under the MIT License, so Doma may use parts of them and has to keep their notice. The program that makes their catalog is in Python and [couldn't be used here](../AGENTS.md#rules-of-the-owner).
