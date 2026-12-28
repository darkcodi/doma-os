# Installer

The images are in the [releases](https://github.com/darkcodi/doma-os/releases). The first one was installed on one laptop, out of another Linux, and nobody has tried it from a real USB drive yet. This page describes how Doma gets onto a USB drive and from there onto a computer.

The same image does three things: it boots a live desktop, installs Doma, and carries a complete profile, so the new machine ends up with the desktop you exported.

## Making an image

**Share → Export to ISO** builds a bootable image in one click, using the mode you chose last time. The first time, it takes the running generation and **Fully Offline**. You can also pick a saved generation or your uncommitted local changes.

Before building, Doma shows:

- the snapshot ID
- which [files](SHARING.md#5-share) go along
- the target architecture and hardware compatibility
- the estimated size of the image
- how much has to be downloaded first

| Mode | On the USB drive | On the destination computer |
| --- | --- | --- |
| **Fully Offline** | The full live desktop, installer, pinned profile, assets and the prebuilt target system with all required packages, drivers and firmware | Try, install and boot the installed desktop without a network connection |
| **Lightweight** | A minimal live environment with networking, the installer, the pinned manifest and trusted cache locations | Download and verify what is missing once, then use it for both the preview and the installation |

### Making the first image

The image of a release comes from the source, without a running Doma to export from. It is an offline one, with Firefox, for a new account:

```sh
nix build .#image                                     # result/doma.iso
```

On a computer without Nix, `tests/nix.sh build .#image` prints a folder. Its image has to come out of the container:

```sh
podman cp doma-nix:FOLDER/doma.iso .
```

The profile for it is in `nix/starter`. Whoever changes `doma.toml` there also makes its checked form anew: `doma profile show --json --profile nix/starter`, sorted with `jq -S`.

Before a release, `build` in there gets the number of its tag, and so does `version` in `Cargo.toml`. Doma only offers versions with a higher number than its own, so a wrong one would keep a computer from ever being updated.

### What goes along

Both modes come from the same reviewed export. Personal files, keys and sign-ins are on the image only if you included them or [added them](SHARING.md#5-share). Host keys and other machine identities never are.

An image may contain unfree software, such as an app or the firmware for a Wi-Fi card. Doma warns you first and names the apps, because whoever passes the image on redistributes what is in it. It never stops you.

Some licenses, such as the one of Linux, also ask whoever passes a program on to say where its source is. For an image of a release, that is this repository and the version of nixpkgs in its `flake.lock`: `nix build github:NixOS/nixpkgs/REVISION#bash.src` gets the source of bash.

Before it finishes an offline image, Doma verifies that everything needed for the live desktop, the installation and the first boot is on it, for the hardware you chose. If a pinned package is no longer available, Doma names it. It never silently substitutes a newer version.

- **Save ISO** writes the image and its checksum.
- **Write to USB** shows the drive's model and capacity, asks separately before erasing it, and verifies what it wrote.

## Starting from the drive

The computer has to start with UEFI. Turn off Secure Boot in its firmware first. Doma doesn't support it yet, so the drive wouldn't start. If Windows is on the same computer, have its recovery key ready before that: Windows may ask for it once Secure Boot is off.

The drive asks what to start, in a dialog like the one you sign in with. The second choice is also inside the live desktop:

- **Try Doma** starts a temporary session. It doesn't write to the internal disks. On a lightweight drive, the apps come with the download in step 2. You can then try them and cancel the installation.
- **Install Doma** starts the installation. On the live desktop it is an icon, and the first line in the Start menu.

## Without a USB drive

A computer that already runs another Linux can start a **Fully Offline** image from memory.

### Try Doma, the app

**Try Doma** does all of it: a [wizard](DESIGN.md#try-doma) that looks at the computer, downloads the image, waits until you have saved your work, and starts Doma. Each release has two files of it:

| File | For | Open it |
| --- | --- | --- |
| `try-doma_VERSION_amd64.deb` | Ubuntu, Debian and their relatives. It brings `kexec-tools` along | Install it, and then it is in the menu |
| `Try-Doma-VERSION-x86_64.AppImage` | All others | Allow it to run as a program in its properties, and then open it |

What it does, from the first page to the last:

1. **It looks at the computer** before anything is downloaded: processor, memory, UEFI and Secure Boot, whether this Linux lets another system start, and the room on the disk. What is in the way is said with what helps.
2. **It downloads one image,** the one of its own version, to `~/.cache/doma-try`. The app knows the size and the SHA-256 of that image, which are written into it when it is made. There is no key and no signature. So an old app always starts its old Doma, and whoever trusts the app trusts that image. A download that breaks off goes on where it was, also the next day. The image stays in that folder for the next time. Nothing else of the app stays on the disk, so delete the folder when you no longer need it.
3. **You save your work,** and say so with a tick. There is no way on without it.
4. **Start Doma asks for your password,** through the other Linux (`pkexec`). Only then does a part of the app run as root. It believes nothing that the window says: it looks at the computer again, copies the image to a place that only root can write to, and compares that copy.
5. **You are signed out in the normal way** if the desktop is GNOME or KDE, so programs can ask about your work. Doma waits until the last of them is done. If you think better of it, it gives up five minutes after its window has closed. The app knows no such way for other desktops, and there everything ends at once.
6. **Only then is Doma loaded and started.** Until that moment, **Cancel** leaves everything as it was. If something stops afterwards, Doma is taken out of memory again, or the next restart would start it by surprise. The next window says why.

It needs a desktop with Wayland. On X11 it opens no window, says so and names what to do.

`nix build .#try-doma` makes both files (`nix/try`), after the image of the same source, because its checksum is in them.

### With a terminal

Put `doma.iso`, `doma.iso.sha256` and `try-doma.sh` from the release into one folder on that computer and type there:

```sh
bash try-doma.sh            # Try Doma
bash try-doma.sh install    # Install Doma
```

It compares the image with its checksum and runs `start-from-linux.sh`, which is on the image. For an image of your own, `try-doma.sh` is in `nix/iso`.

### What it takes

The other Linux loads the whole image into memory, closes all programs and hands the computer over, which Linux calls [kexec](https://man7.org/linux/man-pages/man8/kexec.8.html). From then on, Doma reads nothing from a disk. **Try Doma** leaves the disks alone, and a restart brings the other Linux back. The installer can erase the disk that the other Linux was on, with everything on it.

- **Memory:** 8 GB were enough for an image of 2.8 GB. The app and the script work out what yours needs, and say so before they change anything. For 1.9 GB, that is 4.5 GB.
- **UEFI and Secure Boot:** the same as with a drive. The program `kexec` has to be there, from the package `kexec-tools`.
- **Hardware:** some devices, mostly graphics, don't start properly after a handover. Try Doma first. If something is missing, a USB drive tells you whether the handover is to blame.
- **A way back:** if the installed Doma doesn't start, you need a USB drive to repair the computer. Have one ready.

## Installing

The installer is a wizard: one question on each page, with **Back**, **Next** and **Cancel**. It starts from the profile on the drive. It can also start from your own profile repository: connect to a network, add the new computer's SSH key to your Git host and choose a revision. Your secrets are in there too, encrypted.

### The keyboard

The second page asks for the keyboard, before the first password is typed. It has a search, a picture of the keys and a field to try them. The choice counts at once on the live desktop. It goes into the new profile, so the unlock screen and the sign-in have it, too.

- **While you look for a layout, nothing changes.** It counts as soon as you go on, click into the list or try the keys. Otherwise the search itself would be typed with other letters halfway.
- **Your repository can have another one.** It is in use as soon as the version is read. A line says so and leads back to this page, which shows where the layout is from. The same happens if the computer you choose there has one of its own. If you take another one instead, it counts for this computer alone, and the other layouts of the profile stay.
- **A layout without Latin letters,** such as Greek, can't type a login name and hardly any passphrase. So English (US), or one of yours with Latin letters, comes before it, and `Super+Space` changes over.

With your own repository, the installer also asks which [computer](PROFILES.md#several-computers) this is:

- **A new one** gets a name and everything your computers have in common. You can untick apps it shouldn't have.
- **One from the profile** gets its own setup back. Choose this after a reinstall, or when a new laptop replaces an old one.

1. Check that the hardware is supported.
2. Verify everything on the drive. In lightweight mode, download and verify the missing parts first. If encrypted files came along, ask for their passphrase and open them now, before any disk is erased.
3. Show the destination disk and the partition plan. Doma takes the whole disk, because dual boot isn't supported.
4. Ask for confirmation, and for the passphrase that will encrypt the disk.
5. Partition the disk with [disko](https://github.com/nix-community/disko).
6. Generate hardware settings from the detected hardware and the new disk IDs. Create your account.
7. Install the system, copy the files that came along, and restart.

**Until step 5, no disk has changed.** Canceling, a failed check or an interrupted download leaves the computer as it was.

The disk is encrypted unless you turn that off in step 4. You then type the passphrase whenever the computer starts.

The installed desktop has the exported apps, versions and settings. The profile stays editable, so later updates work as they do on any other Doma machine.

If your profile repository came along, or you installed from it, your secrets are there but still locked. [Another of your computers or your recovery key](SECURITY.md#secrets) opens them, during the installation or later. Until then, Doma works without them.

## Building the images

The [NixOS ISO builder](https://nix.dev/tutorials/nixos/building-bootable-iso-image.html) makes both images. [`isoImage.storeContents`](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/installer/cd-dvd/iso-image.nix) adds the target system, separate from the live environment.

The fully offline image that the source makes, with Firefox, has 1.9 GB. That fits into a single file of a GitHub release, which has to be under 2 GiB. About a fifth of it is firmware. Some things are left out on purpose:

- **Firmware that no PC loads:** for phones, data centers and TV cards, and versions for Wi-Fi from Intel that its driver passes over.
- **What comes over the network when you want it:** printing, once you turn it on, and QEMU, with your first [preview](ARCHITECTURE.md#trying-another-desktop). An image of your own setup has printing on it if you use it.
- **Manuals and a compiler.** Nothing gets compiled during an installation.

A lightweight image had about 2.0 GB before all that was left out, and the destination downloaded 1 GB more. That was measured with a small desktop and fast compression.

Three things are harder than they look:

- **An offline install still builds something.** Disk IDs and drivers are only known on the destination, so a few small parts of the system are built there. [The tools for that](DECISIONS.md#building-on-the-spot-offline) are on the drive.
- **A lightweight download needs somewhere to go.** The internal disk is off limits until step 5, and a whole system may not fit in memory. So it goes to the free space of the USB drive.
- **Your files must not pass through Nix.** Whatever Nix handles ends up in a store that every program can read. Doma adds the files to the finished image itself, and encrypts those you added in the review.

The proof that nothing is missing is [acceptance test 8](TESTING.md#acceptance-tests): boot, install and restart on a machine without a network adapter. The check `vm-from-linux` does the same without a drive, from another Linux and with 8 GB of memory.

## Later

[nixos-anywhere](https://github.com/nix-community/nixos-anywhere) could install Doma on another machine over the network.
