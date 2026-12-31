<img src="crates/look/assets/icons/64/doma.svg" width="96" alt="The Doma logo: a blue, a yellow and a red house side by side">

# Doma OS

## Point. Click. Commit.

**Your desktop is the [NixOS](https://nixos.org/) configuration editor.**

Install an app, arrange your displays or choose which folders survive a restart. Doma turns the choices you make in the GUI into a declarative system profile. You get a reproducible Linux desktop without writing Nix or opening a text editor.

**Rebuild from Git. Roll back a bad update. Lose a laptop, not your setup.**

![The Doma desktop. In Explorer, the Scratch folder is now kept after a restart. In front of it, Your changes lists Blender, its shortcut and the folder, ready to be committed as "Set up my animation studio"](docs/images/desktop.png)

[Version 0.3.0](https://github.com/darkcodi/doma-os/releases/tag/v0.3.0) is the latest release. If you already have Doma, open **Doma Update**.

[Try or install Doma 0.3.0](https://github.com/darkcodi/doma-os/releases/tag/v0.3.0#download). After a fresh installation, sign in and use **Doma Update** for later releases. The installer may [refuse a profile from a newer version](docs/INSTALLER.md#getting-everything-back).

*Doma OS is being built. It runs in virtual machines, and one laptop uses it so far. [Status](docs/STATUS.md) says what works today, and [the design](design/README.md) shows more pictures.*

## A desktop you can get back

Everything about your computer is in one private repository: apps, services, shortcuts, settings, the files you chose, and every version of all that.

Your laptop dies. On the next one, you use an installer that can read your profile, enter the address of the repository and type your recovery key. The apps come back at the same versions, the shortcuts, the wallpaper, your files and your passwords. You press `Super + B` and Blender opens.

An afternoon of trying things out has left a mess? You pick the version from this morning, and the desktop changes while you watch.

Doma is for one person. Your laptop and desktop can share a private repository, each with its own apps, settings and history.

## Your clicks become a commit

| You | Your profile records |
| --- | --- |
| Install Blender | Blender, at the version in your locked package set |
| Assign `Super + B` | The shortcut and the app it launches |
| Change the wallpaper | The image and how it fits the screen |

Doma commits your choices automatically and pushes them to your private repository. To group them into one commit yourself, turn off automatic commits in **Control Panel > Git > Automatic changes**. Then open **Your changes** and commit them as *Set up my animation studio*.

## What you get

- **New laptop. Same desktop.** With a compatible installer, open your profile repository and Doma rebuilds your apps, services, shortcuts and settings. Press `Super + B`. There's Blender.
- **Bad update?** Pick an earlier version in **History** and your desktop changes while you watch. If the update won't start at all, boot the last version that worked.
- **A clean start at every boot.** Right-click a folder and choose **Keep after restart**. Doma clears away the rest.
- **No network?** The image has the full system, to try or install it without a connection.
- **Try it from the Linux you have.** [Try Doma](docs/INSTALLER.md#try-doma-the-app) is an app that starts Doma from memory, without a USB drive. A restart brings your old system back.
- **Your secrets stay yours.** Keys and passwords can be in your repository, encrypted. Your recovery key opens them, and the Git host can't read them.
- **Made as one piece.** The desktop, its core apps and the system underneath are built for each other, so there is nothing to assemble.
- **Fast and quiet.** When nothing changes, Doma does nothing: no polling, no wasted frames, next to no CPU.
- **You already know it.** Grey windows, one bar at the bottom, a menu in the corner and Explorer for your files, in the spirit of an office PC of 2000.

## Read more

- [Vision](docs/VISION.md): why Doma exists and who it is for
- [Design](docs/DESIGN.md): how it looks, and what its apps do
- [Architecture](docs/ARCHITECTURE.md): what it is made of
- [Roadmap](docs/ROADMAP.md): what gets built, in what order
- [Decisions](docs/DECISIONS.md): what is settled and what is still open

Everything else is in the [docs](docs/README.md). Doma is released under the [MIT License](LICENSE).
