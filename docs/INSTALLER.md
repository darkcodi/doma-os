# Installer

There is no image to download yet. This page describes how Doma gets onto a USB drive and from there onto a computer.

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

Both modes come from the same reviewed export. Personal files, keys and sign-ins are on the image only if you included them or [added them](SHARING.md#5-share). Host keys and other machine identities never are.

An image may contain unfree software, such as an app or the firmware for a Wi-Fi card. Doma warns you first and names the apps, because whoever passes the image on redistributes what is in it. It never stops you.

Before it finishes an offline image, Doma verifies that everything needed for the live desktop, the installation and the first boot is on it, for the hardware you chose. If a pinned package is no longer available, Doma names it. It never silently substitutes a newer version.

- **Save ISO** writes the image and its checksum.
- **Write to USB** shows the drive's model and capacity, asks separately before erasing it, and verifies what it wrote.

## Starting from the drive

The computer has to start with UEFI. Turn off Secure Boot in its firmware first. Doma doesn't support it yet, so the drive wouldn't start.

The drive offers two choices, and the second is also inside the live desktop:

- **Try Doma** starts a temporary session. It doesn't write to the internal disks. On a lightweight drive, the apps come with the download in step 2. You can then try them and cancel the installation.
- **Install Doma** starts the installation.

## Installing

The installer starts from the profile on the drive. It can also start from your own profile repository: connect to a network, add the new computer's SSH key to your Git host and choose a revision. Your secrets are in there too, encrypted.

With your own repository, the installer also asks which [computer](PROFILES.md#several-computers) this is:

- **A new one** gets a name and everything your computers have in common. You can untick apps it shouldn't have.
- **One from the profile** gets its own setup back. Choose this after a reinstall, or when a new laptop replaces an old one.

1. Check that the hardware is supported.
2. Verify everything on the drive. In lightweight mode, download and verify the missing parts first. If encrypted files came along, ask for their passphrase and open them now, before any disk is erased.
3. Show the destination disk and the partition plan. Doma takes the whole disk, because dual boot isn't supported.
4. Ask for confirmation, and for the passphrase that will encrypt the disk.
5. Partition the disk with [disko](https://github.com/nix-community/disko).
6. Generate hardware settings from the detected hardware and the new disk IDs. Create your account and fresh host keys.
7. Install the system, copy the files that came along, and restart.

**Until step 5, no disk has changed.** Canceling, a failed check or an interrupted download leaves the computer as it was.

The disk is encrypted unless you turn that off in step 4. You then type the passphrase whenever the computer starts.

The installed desktop has the exported apps, versions and settings. The profile stays editable, so later updates work as they do on any other Doma machine.

If your profile repository came along, or you installed from it, your secrets are there but still locked. [Another of your computers or your recovery key](SECURITY.md#secrets) opens them, during the installation or later. Until then, Doma works without them.

## Building the images

The [NixOS ISO builder](https://nix.dev/tutorials/nixos/building-bootable-iso-image.html) makes both images. [`isoImage.storeContents`](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/installer/cd-dvd/iso-image.nix) adds the target system, separate from the live environment.

With a small desktop, a fully offline image has about 2.8 GB. A lightweight one has about 2.0 GB, and the destination downloads 1 GB more. Both were measured with fast compression.

Three things are harder than they look:

- **An offline install still builds something.** Disk IDs and drivers are only known on the destination, so a few small parts of the system are built there. [The tools for that](DECISIONS.md#building-on-the-spot-offline) are on the drive.
- **A lightweight download needs somewhere to go.** The internal disk is off limits until step 5, and a whole system may not fit in memory. So it goes to the free space of the USB drive.
- **Your files must not pass through Nix.** Whatever Nix handles ends up in a store that every program can read. Doma adds the files to the finished image itself, and encrypts those you added in the review.

The proof that nothing is missing is [acceptance test 8](TESTING.md#acceptance-tests): boot, install and restart on a machine without a network adapter.

## Later

[nixos-anywhere](https://github.com/nix-community/nixos-anywhere) could install Doma on another machine over the network.
