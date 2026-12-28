# Vision

Doma OS is a Linux desktop you set up by clicking. It writes down every choice, so you can go back to any version, undo a change or get everything back on a new computer. It is for one person, and everything about their computer is in one private repository.

## The problem

Settings apps forget. You click your way to a setup that works, and nothing remembers how you got there. When the laptop dies, you start again from memory.

Configuration files remember, but somebody has to write them, and most of them cover a single app. [NixOS](https://nixos.org/) covers the whole system, in a language you have to learn first.

Doma joins the two. You click, and the configuration writes itself.

## Three moments

### You have two computers

You travel tomorrow, and an app is missing on the laptop. You install it from your desktop PC: open Software, tick only the laptop, and push. The laptop gets it with its next **Get changes**.

Your shortcuts are the same on both. Blender stays on the desktop, where the graphics card is. All your computers are described in one repository, and you never wrote a line of it.

### Your laptop dies

You open your private profile repository on a new one and choose a revision. Doma detects the new hardware and rebuilds your apps, services, shortcuts and settings. The files you included come back with it, and your credentials with your recovery key. Press `Super + B`. There's Blender.

### An update goes wrong

You open **History** and pick yesterday's version. The desktop changes while you watch, and nothing newer is lost. If the update won't even start, you boot the last version that worked. Then you compare the two versions and decide which changes to keep.

## Who it is for

- **People who want a finished desktop**, with the apps they need and nothing to assemble.
- **People who like what NixOS promises** and don't want to learn Nix to get it.
- **NixOS users** who would rather click for everyday changes and still want a diff they can read.

Doma is made for one person and all their computers.

## What we hold to

1. **The desktop is the editor.** Whatever Doma offers, you can do without Nix or a text editor. The profile stays readable for anyone who wants to look.
2. **You see it before it happens.** Diffs, reviews and disk plans are there to read before anything is activated or erased.
3. **Nothing acts on its own.** Looking at a repository installs nothing. Changing a setting pushes nothing. Letting a computer get your changes without a click is opt-in.
4. **You have the last word.** It is your computer. Doma starts with safe settings and says what a choice means. Then it does what you decide.
5. **What you reviewed is what you get.** Tests, activation and the installer all use the same pinned snapshot.
6. **Everything is yours, and only yours.** One private repository has it all. Doma warns you if strangers can read it, and encrypts credentials in it in any case.
7. **Losing someone's work is the worst bug.** A clean start must never cost a file that its owner meant to keep.
8. **One system, made as a whole.** Doma has its own desktop, on NixOS. The compositor, taskbar, apps and system are built for each other, and the design comes finished. You choose your apps, shortcuts and settings.
9. **Fast and quiet.** Doma answers at once, and when nothing changes, it does nothing. [Performance](PERFORMANCE.md) puts numbers on that.

## The neighbors

| Project | What it does well | Where Doma goes from there |
| --- | --- | --- |
| [NixOS](https://nixos.org/) and [Home Manager](https://github.com/nix-community/home-manager) | Reproducible systems and home folders, written in Nix | Same foundation, with the GUI doing the writing |
| [Ansible](https://github.com/ansible/ansible) | Sets up many computers from files in one repository | The same idea for one person's computers. The files get written by clicking, and every computer fetches its own changes |

## What Doma leaves out

- **Other desktops and other distributions.** One desktop on one base gets all the care. That excludes GNOME, KDE, other distributions and adding Doma to an existing NixOS installation. Third-party apps run on Doma, but those made for one of those desktops get no special support.
- **A dark mode, custom themes, docks and panels.** Doma has one look, that of an office PC of 2000. You pick the wallpaper and get on with your work.
- **Dual boot.** Doma takes a whole disk.
- **Syncing files.** Small files can be in your repository and travel with commits. Doma moves nothing in the background.
- **Nix code in a profile.** A profile is data. If it can't express what you need, that belongs in your own Doma build, which can be a fork or a local folder.
- **Backups of large files.** Doma restores your setup and the files you included. Photos, films and the data of apps need a backup of their own.
- **Sharing a setup.** Doma has no way to publish yours, and none to open or try that of somebody else.
- **Hosting.** Your repository is on the Git host of your choice.
- **Agents controlling your live desktop.** Agents get screens of their own. You can [show one a single window](SECURITY.md#showing-an-agent-one-live-window), and it can only look.

## How we'll know it works

- A desktop made only by clicking rebuilds from its commit on a clean machine. Only personal files and sign-ins are missing.
- A computer is erased and installed again from its repository. Apps, settings, included files and secrets are what they were.
- Someone who has never seen Nix installs an app, keeps a folder and recovers from a bad update without help.

A machine can check the first two, and the [acceptance tests](TESTING.md#acceptance-tests) do. The third needs people.
