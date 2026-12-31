# Installer

[Try or install Doma 0.3.0](https://github.com/darkcodi/doma-os/releases/tag/v0.3.0#try-it). Until 0.4.0, both the live desktop and a fresh installation start at 0.3.0. To get a later [release](https://github.com/darkcodi/doma-os/releases/latest), sign in after installation, open **Doma Update** in the Start menu and choose **Install**.

From 0.2.7 on, only versions ending in `.0` bring a new image and new copies of Try Doma. The first image was installed on one laptop, out of another Linux, and nobody has tried it from a real USB drive yet.

## Getting everything back

**Check the installer version before erasing a disk.** An installer can refuse a profile saved by a newer Doma, and one new setting is enough for that. So the 0.2.6 installer can refuse a profile from 0.3.0, and the 0.3.0 installer one from a later version. Updating an installed system leaves the installer on the drive unchanged. Keep a separate backup and use an installer that understands your profile.

Whatever you committed and pushed is in your [private repository](PROFILES.md): apps, services, shortcuts and settings, the [files you included](PROFILES.md#files-in-your-repository), your [secrets](SECURITY.md#secrets), and the whole history. So a computer that is erased, broken or lost isn't the end of your setup. You need two things for it: a way into your Git host, and your **recovery key**.

1. Install Doma, on the same computer or on another one, and choose **your own profile repository** where the installer asks what to start with. [Installing](#installing) has the steps.
2. Enter the address of the repository, and the 24 words of your recovery key below it. If you have let [the paper read the repository](DOMA_KEYS.md#the-24-words), nothing else is needed. Otherwise add the SSH key that the installer shows to your Git host first.
3. Select **Replace a computer in my repository**, choose its name and type its recovery key, if you haven't typed the 24 words already. It opens passwords and encrypted files. Without it, everything else comes back, and Doma works without the secrets until something opens them.

**Have you installed Doma already?** On a computer that has no profile yet, **Get your setup back** in the window **Getting started** does the same after the first sign-in. **Restore…** asks for the address, shows what comes back and where it is from, and begins once you say so.

- **What comes back** is the version of the repository, with its history. The computer pushes to it from then on, unless strangers can read it. Then Doma says so and pushes nothing until you enter the address of a private one in Control Panel, under **Git**.
- **What doesn't** is everything you never included: other files, [apps that you opened from a file](APP_ISOLATION.md#from-a-file), sign-ins of browsers, the display layout, host keys and [what each app may do](APP_ISOLATION.md#what-an-answer-means). Files that you keep on the disk are gone with the disk. [They need a backup](VISION.md#what-doma-leaves-out).
- **Looking changes nothing.** Doma checks the profile against the schema of the build it was made with, and refuses one with [missing or escaping inputs](PROFILES.md#imports-and-assets). Somebody else may have changed the repository, so the review lists [what could do harm](SECURITY.md#sensitive-settings) first. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

### On a computer that has Doma already

Once a computer has a profile, nothing replaces it as a whole. Enter the address of the repository in Control Panel, under **Git**, and choose **Get changes**. Both histories then become one, and Doma asks where they differ.

## Where Doma comes from

Open [Doma Update](DESIGN.md#doma-update) in the Start menu. Choose a source under **Where updates come from**. The fields beside it change with your choice.

| Choice | What you get | What Doma Update offers later |
| --- | --- | --- |
| **Official releases** | The newest finished version | The next one |
| **Official branch** | The main branch or another branch of the official repository | What was added to the branch |
| **Fork releases** | The newest finished version of a fork | The next one of the same fork |
| **Fork branch** | The main branch or another branch of a fork | What was added to the branch |
| **Folder** | Doma's source on this computer, including uncommitted edits | What has changed in that folder |

- **A fork is named as `owner/name`,** or by the address of its repository on any Git host.
- **Check now** shows what would change. You can still choose **Cancel**. For a folder, a fork or another source Doma cannot verify as an official release, the window warns that its code will run with full rights.
- **Use this source** prepares the version you reviewed. When it is ready, choose **Activate** in the same window. The version before it stays in [History](DESIGN.md#history). For later updates from the same source, **Install** does both steps.
- **Other versions…** goes to a certain release or commit. A commit stays as it is: nothing newer is offered until you choose a branch or the releases again.
- **Versions for testers,** such as `1.1-rc1`, come only to people who already have one, or if there is no finished version at all.
- **Your packages follow.** [flake.lock](ARCHITECTURE.md#versions-before-a-build) then names the commit you chose and the packages it was made with. If yours are newer, they stay.

A profile remembers which build it was made with. If the installer can [read the profile](#getting-everything-back), it can use that build for a restore.

**Moving from an older Doma.** With **Official releases**, Doma Update can go straight from 0.2.6 to a published version with a [complete list of programs](ARCHITECTURE.md#finished-programs). The older updater may show an unknown download size.

**Moving from an older Folder.** Keep your checkout and edits. The older installer and older Folder builds cannot send the programs that the new Folder needs. In **Doma Update** (on older versions, **System Properties**), choose **Official releases** or use **Other versions…** to choose a published commit with a complete list. Prepare it and choose **Activate**. Once the new services are running, select a [local or paired Build server](DEVELOPMENT.md#building-rust-on-another-computer) and choose **Folder** again in **Doma Update**. A paired PC also needs a compatible server. The installed boot menu must match the folder's firmware inputs.

**Developing on main.** On a compatible installation, choose **Folder** and select the local checkout, even if that commit has no published programs yet. Doma builds the frozen source, including tracked edits, and ignores any earlier release list in the checkout. An unpinned commit cannot be used as a published release.

## Before you update to 0.3.0

Open **Doma Update** in the Start menu and choose **Install**. Sign out and in again once afterwards, and everything new is there. This is what changes for you:

- **Programs ask before they [become root](SECURITY.md#becoming-root).** That includes your own scripts with `sudo` in them. If nobody answers for 5 minutes, it counts as a no. What you type yourself runs as before.
- **Check your backup.** If it runs as you, it can't read your SSH keys and the other [protected files](PROTECTED_FILES.md) any more. Allow it in **Protected files** in Control Panel. Some, such as those written in Python, can only be allowed for 4 hours. Let those run as root, because root can read everything as before.
- **[Doma Keys](DOMA_KEYS.md) starts at your first sign-in.** It takes the place of the password store that your apps have used so far, and takes over what is in there. You don't have to do anything for that.
- **Then write down 24 words, or type the ones that you have.** Until you do, what is in Doma Keys is only on this computer, and a forgotten password would lose it. Doma Keys asks for the words when you put in the first key or login. If you have your recovery key on paper, those are the words. [The 24 words](DOMA_KEYS.md#the-24-words) says what else they open.
- **Apps that you have already keep their access.** Only new ones ask. [Apps from before](APP_ISOLATION.md#apps-from-before) says how to have an older one ask, too.
- **What starts by itself today goes on starting,** and the projects that you have now stay as they are. Doma asks only about new ones.
- **[Mail](DESIGN.md#mail) needs an app password** from your Google Account, and that needs 2-Step Verification. Some accounts don't allow app passwords.
- **The [build server](DEVELOPMENT.md#building-rust-on-another-computer) is off** until you turn it on in Control Panel.
- **Keep your profile repository private.** The entries of Doma Keys travel through it, encrypted, and only if nobody else can read it. It also has the addresses of your Gmail accounts and of senders whose pictures you allow, and that of another computer that builds for you. Messages, passwords of Mail and the keys of the build server stay out of it, so sign in to Gmail and pair the computers again on a new one.

**To go back,** choose the version before in **History**. If Doma Keys has something that the older version won't have, Doma says so first and offers to [write your keys back into their files](DOMA_KEYS.md#turning-it-off). If you start an earlier version before the sign-in, check the keyboard layout: Doma can use the one from that version for the passphrase of the disk and for the password.

**If your Doma is older than 0.2.5,** a few things came before that:

- **Doma commits and pushes by itself.** It commits what you change in its windows when you close the window or change nothing more for 30 seconds. If you have connected a private repository, it also pushes your earlier commits on the same branch. Turn either one off under **Git** in Control Panel, in **Automatic changes**.
- **Seven folders stay after a restart,** even if your profile leaves them out: Desktop, Documents, Downloads, Music, Pictures, Projects and Videos. To make one temporary, right-click it in Explorer and clear **Keep after restart**.
- **Share is gone,** and so is the SSH server. If you sign in to this computer from another one, that stops. A repository for several computers has [a folder for each](PROFILES.md#one-setup-for-one-computer). Yours goes on to work as it is. Don't connect a Doma older than 0.2.5 to one with such folders.
- **In 0.2.1, save your picture in Paint first.** That version forgets it during an update.
- **In 0.2.0, open Updates,** choose **Check now**, then **Update** and at last **Activate**. Save your work first, and sign out and in again afterwards.

### What to be careful with

- **Nobody has used the new parts on a real computer yet.** Tests, virtual screens and virtual machines have. So keep your passwords somewhere else as well for now, and keep a separate backup of your files. [Status](STATUS.md#what-nobody-has-tried-on-a-real-computer) lists what nobody has tried.
- **1Password was a made-up one so far,** and so were Gmail and the accounts for `gh`, `git push` and `cargo publish`. Begin with a login that you don't need, as [Doma Keys](DOMA_KEYS.md#the-trial-with-a-login-that-nobody-needs) describes. Doma uses the 1Password app from Software for it.
- **Doma loads its add-on into Firefox at each start,** because Mozilla hasn't signed it. A new version of Firefox can [end that](DOMA_KEYS.md#without-a-signature) until Doma is repaired. Firefox then saves passwords itself, as before. The add-on is only in the Firefox that comes with Doma or from its regular catalog, and there is none for other browsers.
- **A [passkey](DOMA_KEYS.md#passkeys) that you make in Doma** works on your computers and not on your phone. Nobody has tried one on a real website.
- **A yes for everything a program starts** also counts if somebody else tells that program what to do. [**Once**](SECURITY.md#a-yes-for-everything-it-starts) is the careful choice.
- **Protected files stop programs that collect keys.** They don't stop one that has an allowed program do the work. [What it doesn't stop](PROTECTED_FILES.md#what-it-doesnt-stop) says more.
- **One message can cut a part of Doma off from the others,** if a program that already runs on your computer sends it. It can't read or change anything that way. [Status](STATUS.md#what-is-missing) says when that ends.
- **If the PC that builds for your laptop is off, the build stops.** `DOMA_BUILD_LOCAL=1 cargo build` builds once on the laptop. So far, both sides ran on one computer in the tests, and nobody has tried it with a real laptop and a real PC.

## Making an image

For an [installer release](DEVELOPMENT.md#release-pages), make the image from the source. It has the full live desktop, the installer, and the finished system with all its packages, drivers and firmware, so it needs no network. A new computer starts with the profile in `nix/starter`, which has Firefox and is for a new account:

```sh
tests/queue.sh nix build .#image                      # result/doma.iso
```

On a computer without Nix, `tests/nix.sh build .#image` prints a folder. Its image has to come out of the container:

```sh
podman cp doma-nix:FOLDER/doma.iso .
```

Whoever changes `doma.toml` in `nix/starter` also makes its checked form anew: `doma profile show --json --profile nix/starter`, sorted with `jq -S`. If the two don't fit together, no image is made.

For a new installer (`x.y.0`), set `build` in the starter profile and `version` in `Cargo.toml` to the release number and [prepare the programs](DEVELOPMENT.md#preparing-the-programs) first. A patch takes its number from `nix/archives.json`. Keep the starter profile and workspace version unchanged for a patch and use the previous installer.

Some licenses, such as the one of Linux, ask whoever passes a program on to say where its source is. For an image of a release, that is this repository and the version of nixpkgs in its `flake.lock`: `nix build github:NixOS/nixpkgs/REVISION#bash.src` gets the source of bash.

**A lightweight image** leaves out the apps, and the installer downloads them. The parts for it are there, as `installer-lightweight` in `nix/default.nix`, but no command makes one now.

## Starting from the drive

The computer has to start with UEFI. Turn off Secure Boot in its firmware first. Doma doesn't support it yet, so the drive wouldn't start. If Windows is on the same computer, have its recovery key ready before that: Windows may ask for it once Secure Boot is off.

The drive asks what to start, in a dialog like the one you sign in with. The second choice is also inside the live desktop:

- **Try Doma** starts a temporary session. It doesn't write to the internal disks. On a lightweight drive, the apps come with the download in step 2. You can then try them and cancel the installation.
- **Install Doma** starts the installation. On the live desktop it is an icon, and the first line in the Start menu.

## Without a USB drive

A computer that already runs another Linux can start a **Fully Offline** image from memory.

### Try Doma, the app

**Try Doma** is a [wizard](DESIGN.md#try-doma) that looks at the computer, downloads the image, waits until you have saved your work, and starts Doma. Each new installer comes with the app in two formats.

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

`tests/queue.sh nix build .#try-doma` makes both files (`nix/try`), after the image of the same source, because its checksum is in them.

### With a terminal

Put `doma.iso`, `doma.iso.sha256` and `try-doma.sh` from the [same installer](https://github.com/darkcodi/doma-os/releases/tag/v0.3.0#try-it) into one folder on that computer and type there:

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

**The 24 words** have a field below the address. They can open the repository, if you have told your Git host about the key that follows from them. They show how many entries [Doma Keys](DOMA_KEYS.md) has there, who has changed them last, and which computers they are for. With **Bring the entries of Doma Keys**, those are on the new computer after the first sign-in. The same words then also open your secrets, without a second typing.

In your own repository, you can [set up a new computer or replace one](PROFILES.md#one-setup-for-one-computer). **Set up a new computer** is selected first. Give it an unused name to start with the desktop on the drive. **Replace a computer in my repository** opens the list of existing computers. A replacement gets the name, apps, settings and included files from the selected folder. The other folders keep their hardware, files and keys.

1. Check that the hardware is supported.
2. Verify everything on the drive. In lightweight mode, download and verify the missing parts first.
3. Show the destination disk and the partition plan. Doma takes the whole disk, because dual boot isn't supported.
4. Ask for confirmation, and for the passphrase that will encrypt the disk.
5. Partition the disk with [disko](https://github.com/nix-community/disko).
6. Generate hardware settings from the detected hardware and the new disk IDs. Create your account.
7. Install the system, put the files from your repository into place, and restart.

**Until step 5, no disk has changed.** Canceling, a failed check or an interrupted download leaves the computer as it was.

The disk is encrypted unless you turn that off in step 4. You then type the passphrase whenever the computer starts.

The profile stays editable, so later updates work as they do on any other Doma machine. The system brings [the apps along](ARCHITECTURE.md#systems-with-their-apps-inside), so all of them are there at the first start, also without a network.

If you installed from your profile repository, your secrets are there but still locked. [Your recovery key](SECURITY.md#secrets) opens them, during the installation or later in Control Panel, under Users and Passwords. Until then, Doma works without them.

### The time zone

After you choose the computer, choose a city in your time zone. Search by city, country, abbreviation or difference from UTC. The clock shows the local date and time. With the keyboard, use the down arrow to select a result and Enter to continue.

- **A fresh installation starts with nothing selected.** Choose a time zone before going on, even if you want UTC.
- **When you restore your setup,** the time zone of the computer you chose is selected. Choose **Next** to keep it or choose another one. Going back keeps your choice.

The choice goes into your profile and sets the clock on the new system from its first start. The clock on the live desktop stays as it was.

### The keyboard

The second page asks for the keyboard, before the first password is typed. It has a search, a picture of the keys and a field to try them. The choice counts at once on the live desktop. It goes into the new profile, so the unlock screen and the sign-in have it, too.

- **While you look for a layout, nothing changes.** It counts as soon as you go on, click into the list or try the keys. Otherwise the search itself would be typed with other letters halfway.
- **Your repository can have another one.** It is in use as soon as the version is read. A line says so and leads back to this page, which shows where the layout is from. If you take another one instead, it comes first, and the other layouts of the profile stay.
- **A layout without Latin letters,** such as Greek, can't type a login name and hardly any passphrase. So English (US), or one of yours with Latin letters, comes before it, and `Super+Space` changes over.

## Building the images

The [NixOS ISO builder](https://nix.dev/tutorials/nixos/building-bootable-iso-image.html) makes the images. [`isoImage.storeContents`](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/installer/cd-dvd/iso-image.nix) adds the target system, separate from the live environment.

The fully offline image that the source makes, with Firefox, has 1.9 GB. That fits into a single file of a GitHub release, which has to be under 2 GiB. About a fifth of it is firmware. Some things are left out on purpose:

- **Firmware that no PC loads:** for phones, data centers and TV cards, and versions for Wi-Fi from Intel that its driver passes over.
- **What comes over the network when you want it:** printing, once you turn it on.
- **Manuals and a compiler.** Nothing gets compiled during an installation.

A lightweight image had about 2.0 GB before all that was left out, and the destination downloaded 1 GB more. That was measured with a small desktop and fast compression.

Two things are harder than they look:

- **An offline install still builds something.** Disk IDs and drivers are only known on the destination, so a few small parts of the system are built there. [The tools for that](DECISIONS.md#building-on-the-spot-offline) are on the drive.
- **A lightweight download needs somewhere to go.** The internal disk is off limits until step 5, and a whole system may not fit in memory. So it goes to the free space of the USB drive.

The proof that nothing is missing is [acceptance test 8](TESTING.md#acceptance-tests): boot, install and restart on a machine without a network adapter. The check `vm-from-linux` starts a small image out of another Linux with the app, and the files on the disk stay. A longer one also installed Doma that way, with 8 GB of memory.

## Later

[nixos-anywhere](https://github.com/nix-community/nixos-anywhere) could install Doma on another machine over the network.
