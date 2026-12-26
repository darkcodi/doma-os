<img src="crates/look/assets/icons/doma.svg" width="96" alt="The Doma logo: a blue, a yellow and a red house side by side">

# Doma OS

## Point. Click. Commit.

**Your desktop is the [NixOS](https://nixos.org/) configuration editor.**

Install an app, arrange your displays or choose which folders survive a reboot. Doma turns the choices you make in the GUI into a declarative system profile. You get a reproducible Linux desktop without writing Nix or opening a text editor.

**Rebuild from Git. Roll back a bad update. Share your entire setup with one link.**

![The Doma desktop. In Files, the Scratch folder is now kept after a reboot. Beside it, Your changes lists Blender, its shortcut and the folder, ready to be committed as "Set up my animation studio"](docs/images/desktop.png)

*Doma OS is being built. [Version 0.1.0](https://github.com/darkcodi/doma-os/releases/tag/v0.1.0) is the first one to try. It runs in virtual machines and hasn't been on a real computer yet. [Status](docs/STATUS.md) says what works today, and [the design](design/README.md) opens in any browser.*

## A desktop you can boot from a link

A friend wants to get into animation and asks you for advice.

> What do I need to install?

You send one link.

They open it in Doma and choose **Try**. A disposable virtual machine boots a copy of your desktop, ready to work. They press `Super + B` and Blender opens. Even your keyboard shortcuts come along.

If they like it, they save their own version. If they don't, they close it and nothing on their machine has changed.

## Your clicks become a commit

| You | Your profile records |
| --- | --- |
| Install Blender | Blender, at the version in your locked package set |
| Assign `Super + B` | The shortcut and the app it launches |
| Change the wallpaper | The image and how it fits the screen |

Review the changes in the tray, commit them as *Set up my animation studio* and push. That commit now describes a working animation studio you can rebuild on another machine.

## What you get

- **New laptop. Same desktop.** Open your profile repository and Doma rebuilds your apps, services, shortcuts and settings. Press `Super + B`. There's Blender. Or take everything along on a USB drive, files and keys included.
- **One profile, all your computers.** They share apps, shortcuts and settings, except where you want them to differ. Keep Blender on the desktop only, or install an app on your laptop from your desktop.
- **Bad update?** Pick an earlier version in **History** and your desktop changes while you watch. If the update won't start at all, boot the last version that worked.
- **A clean start at every boot.** Right-click a folder and choose **Keep after reboot**. Doma clears away the rest.
- **Going offline?** Put the full system on a USB drive to try or install it without a connection.
- **Share the setup, keep your secrets.** Keys and passwords can be in your repository, encrypted for your own computers only. When you share, they stay behind, and so do your personal files.
- **Made as one piece.** The desktop, its core apps and the system underneath are built for each other, so there is nothing to assemble.
- **Fast and quiet.** When nothing changes, Doma does nothing: no polling, no wasted frames, next to no CPU.
- **It feels like home.** Compact controls, yellow window tabs and spatial folders, in the spirit of BeOS and [Haiku](https://i18n.haiku-os.org/userguide/data/export/docs/userguide/en/gui.html), with a few modern touches.

## Read more

- [Vision](docs/VISION.md): why Doma exists and who it is for
- [Design](docs/DESIGN.md): how it behaves, and how its look was chosen
- [Architecture](docs/ARCHITECTURE.md): what it is made of
- [Roadmap](docs/ROADMAP.md): what gets built, in what order
- [Decisions](docs/DECISIONS.md): what is settled and what is still open

Everything else is in the [docs](docs/README.md). Doma is released under the [MIT License](LICENSE).
