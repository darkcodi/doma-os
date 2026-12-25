# Vision

Doma OS is a Linux desktop you set up by clicking. It writes down every choice, so you can rebuild your desktop, undo a change or hand a working setup to someone else.

## The problem

Settings apps forget. You click your way to a setup that works, and nothing remembers how you got there. When the laptop dies, you start again from memory.

Configuration files remember, but somebody has to write them, and most of them cover a single app. [NixOS](https://nixos.org/) covers the whole system, in a language you have to learn first.

Doma joins the two. You click, and the configuration writes itself.

## Four moments

### Someone needs what you have

A friend wants to get into animation and asks what to install. You send one link. They choose **Try**, and a disposable virtual machine boots a copy of your desktop, ready to work, down to the keyboard shortcuts.

They remap a shortcut, remove an app and choose **Save Profile As…** to keep their version. Applying it to their own machine is a separate step. Next week you change your setup, and the link still opens the version you sent.

### You have two computers

You travel tomorrow, and an app is missing on the laptop. You install it from your desktop PC: open Software, tick only the laptop, and push. The laptop gets it with its next **Get changes**.

Your shortcuts are the same on both. Blender stays on the desktop, where the graphics card is. All your computers are described in one repository, and you never wrote a line of it.

### Your laptop dies

You open your private profile repository on a new one and choose a revision. Doma detects the new hardware and rebuilds your apps, services, shortcuts and settings. Your files come back from your backup, and your credentials with your recovery key. Press `Super + B`. There's Blender.

If the old laptop still works, it is even easier: [take everything along](SHARING.md#moving-to-a-new-computer) on a USB drive, files and keys included.

### An update goes wrong

You open **History** and pick yesterday's version. The desktop changes while you watch, and nothing newer is lost. If the update won't even start, you boot the last version that worked. Then you compare the two versions and decide which changes to keep.

## Who it is for

- **People who want a finished desktop**, with the apps they need and nothing to assemble.
- **People who like what NixOS promises** and don't want to learn Nix to get it.
- **NixOS users** who would rather click for everyday changes and still want a diff they can read.
- **People who help others get started**: a teacher, a colleague, or the one the whole family calls.

Doma is made for one person and all their computers.

## What we hold to

1. **The desktop is the editor.** Whatever Doma offers, you can do without Nix or a text editor. The profile stays readable for anyone who wants to look.
2. **You see it before it happens.** Diffs, previews, disk plans and exports are there to read before anything is activated, erased or published.
3. **Nothing acts on its own.** Opening a link installs nothing. Changing a setting pushes nothing. Following someone else's updates is opt-in, and so is letting a computer get your own changes without a click.
4. **You have the last word.** It is your computer. Doma starts with safe settings and says what a choice means. Then it does what you decide.
5. **What you tried is what you get.** Previews, tests, activation and the installer all use the same pinned snapshot.
6. **Share the setup, not the person.** Credentials, sessions, personal files and Git history stay behind, unless you decide otherwise.
7. **Losing someone's work is the worst bug.** A clean start must never cost a file that its owner meant to keep.
8. **One system, made as a whole.** Doma has its own desktop, on NixOS. The compositor, Deskbar, apps and system are built for each other, and the design comes finished. You choose your apps, shortcuts and settings.
9. **Fast and quiet.** Doma answers at once, and when nothing changes, it does nothing. [Performance](PERFORMANCE.md) puts numbers on that.

## The neighbors

| Project | What it does well | Where Doma goes from there |
| --- | --- | --- |
| [NixOS](https://nixos.org/) and [Home Manager](https://github.com/nix-community/home-manager) | Reproducible systems and home folders, written in Nix | Same foundation, with the GUI doing the writing |
| [Sekka](https://sekka.computer/) | NixOS with a Rust desktop of its own, a graphical installer, and [Yukimi](https://sekka.computer/yukimi/) for software, updates and going back | The closest neighbor. Doma bets on the profile: one description of the whole desktop that anyone can boot from a link |
| [Olo](https://github.com/benmyles/olo) | A BeOS-style desktop in Rust, made as one ecosystem, with private screens for coding agents | The model for Doma's look, its agent screens and its tight integration. Doma adds a system underneath that can be rebuilt, and writes its own code |
| [Ansible](https://github.com/ansible/ansible) | Sets up many computers from files in one repository | The same idea for one person's computers. The files get written by clicking, and every computer fetches its own changes |
| [Haiku](https://www.haiku-os.org/) | The BeOS desktop, as an operating system of its own | Its ideas, on top of Linux drivers and Linux apps |

## What Doma leaves out

- **Other desktops and other distributions.** One desktop on one base gets all the care. That excludes GNOME, KDE, other distributions and adding Doma to an existing NixOS installation. Third-party apps run on Doma, but those made for one of those desktops get no special support.
- **A dark mode, custom themes, docks and panels.** Doma has one look, in the spirit of BeOS and Haiku. You pick the wallpaper and get on with your work.
- **Dual boot.** Doma takes a whole disk.
- **Syncing files.** Small files can be in your repository and travel with commits. Doma moves nothing in the background.
- **Nix code in a profile.** A profile is data. If it can't express what you need, that belongs in your own Doma build, which can be a fork or a local folder.
- **Backups.** Doma restores your setup. Your files and app data need a backup of their own.
- **Hosting.** Published profiles live in a repository or at an address you choose.
- **Agents controlling your live desktop.** Agents get screens of their own. You can [show one a single window](SECURITY.md#showing-an-agent-one-live-window), and it can only look.

## How we'll know it works

- A desktop made only by clicking rebuilds from its commit on a clean machine. Only personal files and sign-ins are missing.
- Someone opens a link, works in that desktop for an afternoon and closes it. Their own machine is as it was.
- Someone who has never seen Nix installs an app, keeps a folder and recovers from a bad update without help.

A machine can check the first two, and the [acceptance tests](TESTING.md#acceptance-tests) do. The third needs people.
