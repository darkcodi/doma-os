# Profiles

A profile is the description of a desktop: which apps are installed, which services run, which shortcuts exist, which folders survive a restart. Doma writes it as you click. It is plain [TOML](https://toml.io/) in a Git repository, so you can also read it, compare it and edit it by hand. Yours is in `~/.config/doma`, which is always kept.

The key names, the location, the file layout and the values in the tables below are [proposed](DECISIONS.md#filled-in-by-these-docs).

## An example

You install Blender, give it a shortcut and pick a wallpaper. This is the commit *Set up my animation studio*:

```diff
 # doma.toml
 schema = 1
 name = "Animation studio"
 build = "1.0"

 [appearance]
-wallpaper = { file = "doma:plain" }
+wallpaper = { file = "doma:harbor" }

 [software]
 apps = [
   "firefox",
+  "blender",
 ]

 [services]
 printing = true

 [keep]
 folders = [
   "~/Documents",
   "~/Projects",
 ]
+
+[[shortcut]]
+keys = "Super+B"
+open = "blender"
```

Three clicks, three small changes. A picture that comes with Doma is only a name, because every computer with Doma has it. One of your own is copied to `assets/`, so that it is in your repository. The copy goes away again when no setting names it any more. What you put into `assets/` yourself stays.

- **`build`** names the Doma build the profile was made with: a release, or the address of a repository with a branch, release or commit, such as `https://github.com/mira/doma#main`.
- **`apps`** lists packages by their name in nixpkgs. Blender's version isn't here. It follows from the locked package set, which only an update changes. Most apps are [beside the system](ARCHITECTURE.md#the-app-layer) and come without a build.
- **`[software.flathub]`** has the apps from [Flathub](APP_ISOLATION.md#from-flathub), by their ID there. Each has the commit that is its version, a number with 64 digits, so that two computers get the same: `"org.gnome.clocks" = "…"`. **Install** in Software writes it, and Doma Update writes a newer one.
- **`[software.files]`** has apps [from a downloaded file](APP_ISOLATION.md#from-a-file), by their ID. Each has its `title`, its `version` if it has one, the `address` of the file and its `sha256`: `"zcode.…" = { title = "ZCode", version = "4.2.4", address = "https://…", sha256 = "…" }`. Another computer downloads the file, and installs it only if the checksum fits. If it doesn't, or if the file is gone, **Your changes** says so, and everything else goes on. The address starts with `https://` and has no name or password in it. Everybody who can read your repository can read the address, too. An app that you installed from a file without its address isn't in the profile, and nothing in the profile takes it away. If you update an app only on this computer, it keeps that version until the profile names a new one.
- **`services`** are switches that the Doma build offers. `tailscale` turns on the private network, and `tailscale-incoming = false` lets no other device of it connect to this computer. Signing in isn't part of a profile, and neither is what you choose there, such as an exit node.
- **`service-start`** says how a service of systemd starts, if not as it comes: `docker = "never"`, `"when-needed"` or `"by-itself"`. The name is that of systemd without `.service`. One that never starts is masked, so nothing else can start it either. Without its line, it is as before. A build refuses this for what the computer can't start or be repaired without. [Services](DESIGN.md#services) writes it.
- **`[printing]`** has `drivers`, a list for printers that need one. The choices are `brlaser`, `epson-escpr`, `epson-escpr2` and `splix`. They only count while `services.printing` is on. The [print window](#settings-in-domas-apps) remembers the paper and page settings for each app.

## What is in the repository

```text
hosts/thinkpad/
    doma.toml         apps and settings
    *.toml            optional imports
    hardware.toml     disks, displays and drivers
    flake.lock        versions of all inputs, including Doma
    permissions.toml  what each app may do
    protected-files.toml  which files only some programs may open
    firefox.toml      what you have chosen in Firefox, with firefox-bookmarks.toml
    installation      identifies this installation
    assets/           wallpaper, photos and other files the setup needs
    home/             included files
    secrets/          encrypted files and passwords, and public keys in keys.toml
hosts/desktop/        the other computer's own set of files
```

There is no Nix code in here. Doma generates the small flake that reads a profile, so it [never comes from someone else](DECISIONS.md#no-code-in-a-profile).

A single `doma.toml` without a lock file uses the versions that its Doma build was released with.

### Wi-Fi sign-ins

Each network that you include in Control Panel has its own `[[wifi]]` table and one encrypted file. For example, `name = "Campus"` and `password = "wifi-campus"` point to `secrets/wifi-campus.age`. If the table also says `account = true`, that file holds the user name and the password together for PEAP with MSCHAPv2. Neither goes into the text of the profile. A shared Wi-Fi password keeps its old format.

To remove just Campus by hand, go to your profile folder, for example `~/.config/doma/hosts/thinkpad`.

1. Open `nano doma.toml`. If the network is in an imported file, open that file instead. Find the `[[wifi]]` table with `name = "Campus"` and note what its `password` entry says.
2. Delete that whole table, including its `[[wifi]]` line. Save the file.
3. Run `rm secrets/wifi-campus.age` for this example. Use the exact name from `password` with `.age` added. It can have a number at the end. If you have shared a file between entries by hand, keep it until the last one is gone.

This removes the sign-in from the current profile. Earlier commits keep their encrypted copies. Any connection saved separately on this computer stays until you choose **Forget**.

## One setup for one computer

One private repository can hold all your computers, each with its own setup on the same branch. Each folder under `hosts/` is a complete profile. Nothing at the root supplies defaults. Paths in the rest of this page start in the folder for your computer.

- **On a new computer**, choose a name that is still free. Its initial apps and settings come from the installation drive.
- **To replace a computer**, choose its name in the installer. Only that setup gets the new hardware and installation ID. Use that computer's recovery key for its encrypted files.
- **On the disk**, `~/.local/state/doma/local.toml` records the name and installation ID. A different ID, a missing folder or a name collision stops Doma from writing into somebody else's setup.
- **In History and Your changes** you see your computer's setup. A push includes earlier commits on the whole branch. Doma can take in changes to other computers without applying their settings here.
- **Every clone contains all the files and history.** A Git login that can push can change any of them by hand. Encrypt anything another computer should be unable to read.

Earlier profiles with `doma.toml` at the root still use their original format, including any shared settings. Doma never converts an existing repository automatically. Keep using it with that format until you have prepared a separate checkout and matched the local name and installation ID. Older versions of Doma need the old layout.

## What comes from where

On a new computer, or on the same one after a new installation, [the profile brings back your setup](INSTALLER.md#getting-everything-back). Other things have other sources.

| What you need | Where it comes from |
| --- | --- |
| Apps, versions, services, desktop settings and folders to keep | The selected profile, its assets and locked inputs |
| Disk layout, device settings and machine identity | Local setup on the new computer |
| Files you included | The profile repository |
| Encrypted files and passwords | The profile repository, once [the recovery key](SECURITY.md#secrets) opens them |
| Sign-ins, such as those of a browser or Tailscale | A fresh sign-in |
| All other files and app data | Your backups |

## Three questions about every setting

Each setting declares three things. The rest of Doma relies on them: History reads the scope, the profile service reads the storage and activation.

| Question | Declared as | Values |
| --- | --- | --- |
| What is it about? | Scope | `system` is about the desktop, `private` about you, and `host` about this computer. Going to an earlier version in History changes the first one only |
| Where is it written? | Storage | `profile` (a `doma.toml`), `host` (the other files of one computer), encrypted `secret`, or `local` state outside Git |
| When does it take effect? | Activation | `immediate`, `live`, `rebuild` or `reboot` |


| Setting | Scope | Storage | Activation |
| --- | --- | --- | --- |
| Keyboard shortcuts, night light, wallpaper, folders in the Start menu, which app opens a file, when the picture comes and the password is needed, the screen saver | `system` | `profile` | `live` |
| When the displays switch off and the computer sleeps, lid, power button, power mode and battery | `host` | `profile` | `live` |
| Speed of the mouse, everything about the touchpad and the TrackPoint | `host` | `profile` | `live` |
| Whether one click opens files | `system` | `profile` | `live` |
| [Where each tray icon appears](#the-taskbar) | `system` | `profile` | `live` |
| Left-handed, acceleration, direction of the wheel, speed of a double-click, size of the pointer, `Ctrl` twice | `private` | `profile` | `live` |
| Which photos the screen saver shows | `private` | `profile` | `live` |
| Apps | `system` | `profile` | `live`, or `rebuild` for the few that [need a part of the system](ARCHITECTURE.md#apps-that-need-a-part-of-the-system) |
| Apps from Flathub | `system` | `profile` | `live` |
| Apps from files | `system` | `profile` | `live` |
| Services and how they start, drivers for printers | `system` | `profile` | `rebuild` |
| [How old a package has to be](#how-old-a-package-has-to-be), and exceptions | `system` | `profile` | `rebuild`, and `live` for exceptions |
| [What Doma asks and looks for](#security) | `system` | `profile` | `live` or `rebuild`, see there |
| Kernel | `system` | `profile` | `reboot` |
| Folders to keep | `system` | `profile` | `live` |
| What may go at a restart without a warning | `private` | `profile` | `live` |
| Time zone, and whether the time comes from the internet | `private` | `profile` | `live` |
| Display layout | `host` | `host` | `live`, with a countdown |
| [What several displays show](#several-displays) | `host` | `host` | `live` |
| How long earlier versions and cleared files stay | `private` | `profile` | `live` |
| Volume, brightness | `host` | `local` | `immediate` |
| Wi-Fi passwords and other credentials you want to have after a new installation | `private` | `secret` | `rebuild` |
| Signed-in sessions, the sign-in to Tailscale and what you choose there, paired devices, your password | `private` | `local` | `immediate` |
| [Settings in Doma's apps](#settings-in-domas-apps), file dialogs and automatic priority lowering | `private` | `profile` | `live` |
| [Mail](SECURITY.md#mail) account addresses, sender choices, selected inbox, pane width, Build Monitor layout and build tools | `private` | `profile` | `live` |
| [Build server](SECURITY.md#the-build-server) mode, remote IP address, incoming builds, resource limits and project permissions | `host` | `profile` | `live` |
| Gmail sign-ins and remote build pairing keys | `private` | `local` | `immediate` |
| [What each app may do](#what-each-app-may-do) | `private` | `profile`, in a file of its own | `immediate` |
| When an app has used something, and answers for one time or until it is closed | `private` | `local` | `immediate` |
| Included files | `system` | `profile`, in `home/` | `live` |
| Encrypted files | `private` | `secret` | `live` |
| The SSH key for your Git host | `private` | `local` | `immediate` |
| Automatic commits and pushes | `host` | `profile` | `live` |
| Name and email for new commits in this profile repository | `private` | `local` | `immediate` |
| Your account name | `private` | `profile` | `rebuild` |
| Your name and your picture | `private` | `profile` | `rebuild` and `live`. The sign-in and the lock screen have both at once. A photo is a [file](#a-photo-of-your-own) |

Doma saves your choice of name and email in `user.name` and `user.email` in the local Git configuration of your profile repository. It leaves other repositories and your global Git settings alone. Each commit records both values, and earlier commits keep the values they were made with. Change them in **Control Panel > Git**.

A clean root would forget your password at every boot. Its hash is therefore kept in persistent storage, and never in the profile.

### Settings in Doma's apps

Change a setting in an app and the profile service writes it for the selected computer. A new or restored installation gets the same choices from the profile. For example, these lines turn on digit grouping in Calculator, turn off word wrap in Notepad and choose a list for one folder in Explorer.

```toml
[preferences.calculator]
digit-grouping = true

[preferences.notepad]
wrap = false

[preferences.explorer.folders."~/Projects"]
view = "list"
```

Remove a choice and the app uses its usual value again. A missing table gives the app all its usual values. In an older profile with shared settings, a computer's own app table replaces the shared one. An empty table on that computer restores the defaults there.

| Tables under `[preferences]` | What follows the profile |
| --- | --- |
| `terminal`, `notepad`, `calculator` | Terminal colors, cursor, font size, scrollback limit, the marks for root and other computers and `checks-paste` for [risky pastes](SECURITY.md#a-paste-into-terminal), Notepad's text and status bar options, digit grouping |
| `explorer`, `dialogs` | New windows, the folder tree, columns, archive handling, the view of My Computer, each folder's view, sort order, hidden files and icon positions, and how file dialogs show files |
| `paint` | Tool, colors, palette, drawing and text options, grid and how to mark a screenshot |
| `tasks`, `watcher`, `services`, `events`, `devices` | Tabs, columns, grouping, filters, log choice, refresh speed, disabled startup entries, automatic priority lowering and the apps it leaves alone |
| `printers`, `print` | Folder view, queue status bars, installed printers and the default for this computer, and each calling app's paper, margins, two-sided printing, header and footer |
| `settings`, `software`, `updates` | Control Panel icon view, **Show each battery** in Power Options, showing installed apps only, Debian package sources, expanding update details |
| `minesweeper`, `solitaire` | Level, custom board size and mine count, question marks, card back, rules and status bar |

**Debian packages.** Under `[preferences.software]`, `extrepo` is on unless set to `false`. This lets Software look up publishers in [Debian’s directory](https://packages.debian.org/trixie/extrepo). The `extra` list holds repositories you added yourself, even when extrepo is off. Each line has five parts separated by spaces. They are the HTTPS address of the repository, suite, component, HTTPS address of its signing key and SHA-256 of that key file. Get the checksum from the publisher. Keep passwords out of these addresses.

**Names can be private.** Anyone who can read the repository can see the package sources you added, the folder names and icon names in Explorer settings, the apps you exempted from automatic priority lowering and disabled startup commands. Earlier commits keep earlier choices. The profile doesn't include open windows, folder history, the last folder in a file dialog, files being edited, drafts, terminal contents, print jobs, journal entries, games in progress or scores.

On the first sign-in after the update, Doma brings over the old choices once if the selected profile has no `[preferences]` section. Even an empty section tells Doma to use the profile as it stands. After that, loading a different profile or removing a setting never brings back the old local choices.

**Printers.** When printing is on and the print service answers at that first sign-in, Doma brings over permanent printers it knows how to set up, including the default if it is one of them. A printer's address, name, place and any model chosen for its driver can be read by anyone who can read the repository. Doma skips addresses with a login or password, printers an app found for just one job and drivers it can't identify.

```toml
[preferences.printers]
default = "Office"

[preferences.printers.queues.Office]
address = "ipps://office.local/ipp/print"
name = "Office printer"
place = "Study"
```

The key `Office` stays the same even if the name on screen changes. Restoring the profile creates missing queues when possible. It leaves a different printer with the same key alone. An empty profile leaves existing printers alone. To take one away, use **Remove…** in Printers.

### Mail and Rust builds

**Mail** keeps the account addresses in order, the selected address and the divider under `[mail]`. `mail.logos` lists the receiving accounts that look up sender logos automatically. The default is an empty list. The logo cache stays on this computer. Under `[mail.pictures]`, each receiving account has a list of sender addresses for automatic picture downloads. An older `[mail.render]` list only concerned offline formatting. It never grants a download. Anyone who can read the profile repository can see those addresses, including earlier choices in Git history. [Doma Keys](DOMA_KEYS.md) keeps sign-ins, and only on this computer. On a new one, sign in again. Messages, picture URLs, attachments and drafts never go into the profile.

**Build Monitor** keeps the pane divider and log wrapping in `[build-monitor]`. History uses `columns` for its widths and sort order. The list of current jobs uses `live-columns`. Measurements and build records stay on the computer. **Build server** keeps its mode, incoming switch, remote destination, limits and project permissions in `[build-server]`. The compiler and linker choices for the computer, its projects and their packages are in `[build-tools]`. The repository contains no connection keys. On a restored computer, pair again with the saved address. Until then a command aimed at that computer stops.

For Git projects, the build computer recognizes compiler and linker choices by the repository address and the workspace inside it. [Copies without the address](DEVELOPMENT.md#choosing-build-tools) can belong to it, too. The address itself stays out of the build settings. A different client keeps its own choices. Network and device permissions remain tied to the particular client and checkout. A new clone elsewhere cannot inherit them by claiming a repository address.

On the first sign-in after the update, Doma imports existing choices where the profile has none. Later, loading a profile without a setting restores that setting's default. Builds read a local copy of the current choices. Reports, caches and worktrees stay on the build computer.

### Automatic changes

In **Control Panel > Git > Automatic changes**, turn either choice off to do that part yourself in **Your changes**. These are the defaults.

```toml
[changes]
auto-commit = true
auto-push = true
automatic = false
```

The third setting controls [getting changes from your repository](ARCHITECTURE.md#getting-changes-from-your-repository). It is independent of both boxes and has no control in the window.

### A photo of your own

The picture beside your name can be a photo. It is no setting: if the profile has a file `assets/account-photo.png`, that is the photo. No line in `doma.toml` names it.

- **An older Doma still opens the profile.** It refuses values that it doesn't know, so there is none. `picture` keeps the drawing that was chosen before, and an older Doma shows that.
- **It is small.** Doma keeps only the square in its middle, 256 by 256 pixels or less, which is enough for any display. The photo that you chose stays where it is. When and where it was taken isn't in the copy.
- **It is in your private repository without encryption,** as your name is, so that it is back once you restore your setup. Once you take it away, earlier versions still have it.
- **Going back in History leaves it as it is,** as it does with your name and the drawing.

For the sign-in, Doma's profile service puts the pixels beside your name in persistent storage, see [Security](SECURITY.md#pictures-from-strangers).

The time zone is used before you sign in, too, when nobody can read your profile yet. So the last one that counted is kept in persistent storage, together with the switch for the time from the internet. The date and time that you set by hand aren't a setting. They are only on the clock of that computer.

### What each app may do

Your answers about [isolated apps](APP_ISOLATION.md) are in `permissions.toml`, in the folder of this computer. Paths belong to one computer, so each has its own answers.

```toml
# What each app may do on this computer. Doma writes a line for each answer.

all-apps.camera = "off"
all-apps.folder."~/Secret" = "closed"
app.blender.address."*.blender.org" = "yes"
app.blender.first-start = "answered"
app.blender.folder."~/Pictures" = "read"
app.blender.internet = "ask"
```

- **Each line is one answer,** so a diff says what has changed. **Your changes** and History say it in words: *What Blender may do: ~/Pictures Read*. The name that Doma suggests for a version has only the app in it, and no path or address.
- **It is a file and no part of `doma.toml`,** because an older Doma refuses keys that it doesn't know. One without this file commits and pushes it like any other, and doesn't follow it.
- **An answer counts before it is in here.** If the profile can't be written, it gets the answer later.
- **You can edit it by hand** while you are signed in, and that counts at once. To take an answer away, take its line out. If you delete the whole file, Doma writes it again.
- **What Doma can't read gives no app more.** If a line about an app is wrong, only what refuses that app something still counts. If the file isn't TOML, that goes for all of them. Then Doma writes it anew with what counts on this computer. A link in its place, or a file of more than 1 MB, says nothing.
- **Apps from before isolation aren't in here,** because nobody has answered that. Neither are files that you chose in a dialog.

### Which files are protected

`protected-files.toml`, in the folder of this computer, has what differs from [Doma's own list](PROTECTED_FILES.md#what-is-protected). So most computers don't have it.

```toml
# Which files only some programs may open. Doma writes this.

[ssh-keys]
refuse = ["openssh*:bin/ssh-add"]

[telegram]
open = true

["~/Documents"]
allow = ["libreoffice:*", "restic:bin/restic"]
```

- **The names of the usual six** are `ssh-keys`, `github-token`, `firefox`, `1password`, `telegram` and `passwords`. With `open = true`, every program can open one of them. A folder is protected if it has a table.
- **`allow` and `refuse`** name programs without a version: the package, and then the file in it. A `*` stands for anything within a name, and `libreoffice:*` is all of the package.
- **`on = false`** in the first line turns all of it off.
- **Editing it opens nothing.** What is stricter counts at once. For everything that opens something, Doma asks first. After **Don't allow**, the file says again what counts.
- **Your changes** and History say it in words: *Protected files: protect ~/Documents*. The name that Doma suggests for a version is only *Protected files*.
- **Going back in History leaves it alone,** as with what each app may do.

### What you have chosen in Firefox

What you set in Firefox is in two files in the folder of this computer, and Doma keeps both sides the same. Doma writes a file as you click in Firefox. What you change in a file gets into Firefox once it is closed.

| File | What is in it |
| --- | --- |
| `firefox.toml` | Settings, the look and the buttons, search engines, extensions, containers, what each website may do, and what opens which file or link |
| `firefox-bookmarks.toml` | Your bookmarks, a table for each folder |

```toml
# What you have chosen in Firefox. Doma writes it as you click there. Firefox takes a change of this file at its next start.

[firefox-settings]
"browser.startup.page" = 3  # Open previous windows and tabs

[extension."uBlock0@raymondhill.net"]
name = "uBlock Origin"
private-windows = true

[site."https://meet.example"]
camera = "allow"
```

- **Two switches turn it off:** `settings = false` and `bookmarks = false` in the table `[firefox]` of `firefox.toml`. Without a line, each of them is on. Off, Doma leaves that part of Firefox alone.
- **The first time, nothing goes into a version by itself.** What you have in Firefox stands in **Your changes**. **Discard** there takes the file away and turns that part off, and Firefox keeps everything. Later clicks are [automatic changes](#automatic-changes). If more than half of something is gone at once, it waits in **Your changes**, too.
- **Whatever opens something is asked about,** if it is in a file and you haven't clicked on it: a new extension, a proxy, another search engine, a website that may use the camera. After **Don't allow**, the file says again what counts. Without an answer, nothing changes, and Doma asks again after the next sign-in.
- **Extensions come from addons.mozilla.org** by their ID. One that is gone from the file is turned off and keeps its data.
- **Logins, cookies, history, Firefox Sync and the zoom of single websites** are never in there. Doma doesn't take names that it doesn't know, and says so in **Your changes**.
- **When you look at an earlier version,** Firefox gets its settings, and **Return** brings back those of today. Bookmarks stay as they are.
- **Only the Firefox of the Start menu takes part,** with the profile that it opens. ESR, Beta, Developer Edition, one from Flathub and a profile of Home Manager are left alone.

## Folders to keep

An entry under `[keep]` in `folders` makes a folder survive restarts, along with everything in it. A folder without its own rule is `inherited` when a folder above it has one, and `temporary` otherwise.

| Rules in the profile | Folder | State |
| --- | --- | --- |
| None | `~/Sample` | `temporary` |
| None | `~/Projects` | `persistent`. Doma [keeps it without an entry](#what-is-kept-without-an-entry) |
| `~/Sample` | `~/Sample` | `persistent` |
| `~/Sample` | `~/Sample/Projects` | `inherited` |
| `~/Sample/Projects` | `~/Sample` | `temporary` |
| `~/Sample/Projects` | `~/Sample/Projects` | `persistent` |
| Both of them | `~/Sample/Projects` | `persistent` |
| `~/Samp` | `~/Sample` | `temporary`. A rule matches whole folder names |

- Keeping a folder that is already inherited adds nothing to the profile.
- Keeping a parent of a kept folder leaves the first rule alone. The files that were already kept stay where they are.
- A folder inside a kept folder is always kept. An entry under `temporary` doesn't change that.
- A path starts with `~/`, contains no `..` and doesn't pass through a symbolic link.
- Going to an older version in [History](DESIGN.md#history) never removes an entry. Neither does [getting changes](ARCHITECTURE.md#getting-changes-from-your-repository).

### Individual files

To keep a file in a temporary folder, choose **Keep after restart** on the file. Its neighbours remain temporary. The profile records the name alone.

```toml
[keep]
files = ["~/Scratch/notes.txt"]
```

The folder helper brings the last saved file over from the previous root. Saving a new version over the old one works as usual. A link or a folder in its place is never brought over by this rule. To take the contents to another computer, choose **Include in repository** separately.

Explorer updates the rule when it moves or renames the file or its parent. Deleting the file in Explorer removes the rule, and Undo brings it back. Other programs leave the rule at the same path. If no file is there, nothing comes back. A new regular file at that path is kept.

### What a new profile keeps

A new profile starts with a set of these entries, so that nobody loses work to a clean start:

- **Personal folders:** Desktop, Documents, Downloads, Music, Pictures, Projects and Videos
- **App settings, data and sign-ins:** `~/.config`, `~/.local/share`, `~/.local/state`, `~/.ssh` and `~/.gnupg`

Doma creates these folders if they are missing. You can change the entries in your profile. An update leaves your list alone.

### What is kept without an entry

From version 0.2.5, Doma keeps the seven personal folders above even if your profile never listed them or you removed their entries. This also applies to older profiles. The update leaves your profile unchanged. If you meant a folder to be temporary, clear **Keep after restart** in Explorer.

| What | At a restart |
| --- | --- |
| The seven personal folders and the five folders for app settings, data and sign-ins above | Kept, with or without an entry |
| Doma's own `~/.config/doma` and `~/.local/state/doma` | Always kept |
| What shells and other programs put right into Home and people miss: the history of the terminal such as `~/.bash_history`, settings such as `~/.bashrc` and `~/.gitconfig`, sign-ins such as `~/.netrc`, and the profiles of older browsers in `~/.mozilla` and `~/.pki` | The folder helper brings them over, as it does with included files |
| What programs make again: `~/.cache`, `~/.npm`, `~/.nv` and files such as `~/.Xauthority` | Erased, without a warning |
| Everything else | Erased, after a warning |

The list is in `crates/profile/src/restart.rs` and nowhere else. Explorer, Control Panel, the question before a restart and the folder helper all go by it.

You have the last word. Take the tick from **Keep after restart** on `~/.config`, and it goes into the list of what may go:

```toml
[keep]
temporary = ["~/.config", "~/Scratch"]
```

Doma erases what is in there without a warning. **Don't warn again** puts a folder or file there, and **Keep after restart** takes it out. An entry under `folders` or `files` counts before one under `temporary`. To make a personal folder or an app folder temporary by hand, remove it from `folders` and add it to `temporary`.

### What nobody knows

An [isolated app](APP_ISOLATION.md) has a home folder of its own in `~/.local/share/doma/rooms`, so all of its data is kept. The others can store theirs anywhere, such as in `~/.thunderbird`. To make sure you don't find out too late, Doma lists the temporary folders and files that are new before every restart, and in [Control Panel](DESIGN.md#control-panel) under **Storage**. In both places, one click keeps a file or folder, or stops the warnings about it.

## Shortcuts

A `[[shortcut]]` has `keys` and one thing to do:

| Key | What happens | Example |
| --- | --- | --- |
| `open` | Opens an app: one of Doma's own, or one from `apps` | `open = "explorer"` |
| `run` | Runs a shell command | `run = "notify-send Tea"` |
| `do` | Does something with the desktop itself | `do = "maximize-window"` |

Doma's own apps are `explorer`, `changes`, `settings`, `software`, `updates`, `history`, `search`, `about`, `devices`, `events`, `mail`, `builds`, `printers`, `services`, `tasks`, `calculator`, `minesweeper`, `solitaire`, `notepad`, `paint`, `snipping`, `terminal` and `viewer`. `about` is System Properties, `viewer` is Picture Viewer, `devices` is Device Manager, `events` is Event Viewer, `builds` is Build Monitor, `printers` is the folder Printers, and `tasks` is Task Manager. With `do`, a shortcut can `lock`, take a `screenshot`, `close-window`, `next-window`, `minimize-window`, `maximize-window` and move the window to the `other-display`. The value `nothing` turns off a shortcut that Doma has [from the start](DESIGN.md#windows).

**Older profiles go on working.** Doma reads some names from before 26 December 2026 and never writes them:

| Before | Now |
| --- | --- |
| `open = "files"`, `open = "tray"` | `explorer`, `changes` |
| `do = "hide-window"`, `do = "zoom-window"` | `minimize-window`, `maximize-window` |
| `do = "workspace-1"` to `"workspace-9"` | Nothing happens |

## The Start menu

Doma sorts the apps into [folders](DESIGN.md#the-taskbar) by itself. An entry under `[start-menu]` puts one somewhere else:

```toml
[start-menu]
blender = "Work"
"org.inkscape.Inkscape" = "Work/Drawing"
steam = ""
```

Here, Blender is in the folder Work, Inkscape in a folder inside of that, and Steam in none. The app is named by its desktop file, without the ending, or as one of Doma's own. A folder is there as long as an app is in it, so an empty one can't be kept. An entry for an app that isn't installed on a computer does nothing there. ([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

## The taskbar

The [shortcuts beside Start](DESIGN.md#the-taskbar) are in order from left to right. Use the same app names as in the Start menu.

```toml
[taskbar]
pins = ["explorer", "firefox", "notepad", "terminal"]
```

Without this setting, Doma shows Explorer, a browser if one is installed, and Terminal. With `pins = []`, only Show the desktop stays. An app that is missing on one computer keeps its place in the profile.

[Tray Icons](DESIGN.md#tray-icons) keeps one line for each icon you move or hide. The whole name goes in quotes, including the dots.

```toml
[tray-icons]
"tray.awake" = "arrow"
"app.TelegramDesktop" = "hidden"
```

Here the cup for Stay awake is behind the arrow and Telegram’s icon is hidden. An icon without a line appears in the tray whenever it is in use. Choosing **In the tray** removes the line and has the same effect as `"tray"`. The choices apply on every display and stay in the profile when an app closes.

## Which app opens a file

**Open with** in Explorer can count for once or for always, and [Default Programs](DESIGN.md#default-programs) in Control Panel has all of these choices. A choice for always is one line for each kind of file:

```toml
[open-with]
"text/plain" = "terminal"
"image/png" = "gimp"
"application/vnd.ms-excel" = "org.gnumeric.gnumeric"
"x-scheme-handler/https" = "firefox"
```

- **The kind is a [MIME type](https://www.iana.org/assignments/media-types/media-types.xhtml),** because file managers and browsers on every Linux go by them. `text/plain` also counts for other files with text in them, such as `.toml`, unless they have a line of their own.
- **A kind of link is `x-scheme-handler/` and what stands before the colon.** A browser needs `x-scheme-handler/http`, `x-scheme-handler/https`, `text/html` and `application/xhtml+xml`. Default Programs writes all four.
- **Every line is a [sensitive setting](SECURITY.md#sensitive-settings),** because the app gets whatever you open, and an address can have a sign-in in it. A program from outside Doma can't choose another app for any kind of link or file without your yes, and can't take a line away either.
- **The app is named by its desktop file,** as in the [Start menu](#the-start-menu).
- **An app that isn't on this computer is no mistake.** The next one that can open the file takes over there.
- **Without a choice, web addresses and web pages go to a browser at first,** to Firefox before others, and not to another app that says it can open them, such as ChatGPT.
- **Other programs follow,** such as Firefox. Doma writes what opens each kind to `~/.config/doma-mimeapps.list`, which counts before `~/.config/mimeapps.list` in a session of Doma. That has your choices, and for every other kind the app that opens it now. If something else changes this file, Doma writes it again. ([The standard](https://specifications.freedesktop.org/mime-apps-spec/latest/) for both files)
- **An app that wants to open something [has to ask](DESIGN.md#an-app-that-wants-to-open-your-files-and-links).** A new one that says what it can open asks, and so does one that writes itself into `~/.config/mimeapps.list`, as `xdg-mime` and `xdg-settings` do. Doma never changes that file. What was in it the first time that Doma looked still counts. With `default-apps = false` in `[security]`, nobody is asked, and every line in it counts for the kinds that your profile doesn't have. Its `[Added Associations]` never count as a choice.
- **If you say no and no other app opens that kind,** it stays without one. Doma then opens nothing. Programs that read only a part of the list, such as `xdg-mime`, can still name the app.
- **If an app goes,** the next one that can open the kind takes over without a question. What Doma remembers about all this is in `~/.local/state/doma/openers.json` and not in your profile.

**Your changes** says "Text files open with Terminal". ([Proposed](DECISIONS.md#filled-in-by-these-docs): the name of the key)

## When nobody is there

Four things happen by themselves if nobody touches the computer. Each time is a number of minutes from 1 to 1440, or `"never"`, and each counts from the last touch:

```toml
[away]                      # While the computer is plugged in
picture = 5                 # The screen saver covers the displays. The first movement or key takes it away
password = 10               # From here on, nobody gets in without the password
displays-off = 15
sleep = "never"

[away-on-battery]           # While it isn't
picture = 5
password = 10
displays-off = 10
sleep = 20
```

These are the values that count if the profile says nothing. A computer without a battery only uses `[away]`. In `hosts/laptop/doma.toml`, the same lines count for that computer alone.

- **They come in any order.** With `password = 5` and `picture = 10`, the session locks first, and the picture comes together with that. Nobody is there, so nobody needs the dialog.
- **A change counts at once,** also in the middle, and so does plugging in or out. If something is late by then, it happens right away. What has happened already stays until somebody touches the computer.
- **`password = "never"` turns the password off.** Then nothing locks by itself, and waking up doesn't ask for it either, whatever has put the computer to sleep. `Super+L`, **Lock** and **Lock now** still lock. If it is only turned off for one of the two sections, a computer with a battery still locks before it sleeps, because nobody knows where it is opened again. To lock later or never is a [sensitive setting](SECURITY.md#sensitive-settings): another program can't do that without a question, and a profile from somebody else shows it first.
- **A video, a game or a shared window holds all of it up,** and music or a download only the sleep. [Architecture](ARCHITECTURE.md#when-nobody-is-there) says how Doma knows. After the end, the minutes count from there.
- **Without a profile nothing happens by itself,** such as while Doma is being installed.

Display Properties and Power Options change them, and so does the command: `doma profile set away.displays-off 20`. The times for the displays and for sleeping belong to this computer. ([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

### The screen saver

What the picture shows:

```toml
[screen-saver]
shows = "doma-street"       # Doma at night. Or "village", "lighthouse", "blue", "photos", "none"
photos = "~/Pictures/Norway"
next-photo = 60             # Seconds, from 5 to 86400
folders-below = true
random = false
```

- **Everything from `photos` on is only for `shows = "photos"`.** It is one picture, or a folder with pictures.
- **If no photo can be shown,** because all of them are gone or broken, the displays are plain blue with the time. If nobody can read this setting, it is the street at night. The lock never depends on it.
- **With `"none"`,** nothing covers the displays before the password is needed, whatever `picture` says. The dialog for the password then stands on plain blue.
- **A photo changes together with the clock** if you leave it at 60 seconds. A shorter time wakes the computer more often, but only while the displays are on.

## Sounds

What Doma plays when something happens. Without this section, everything has the sound that comes with Doma:

```toml
[sounds]
on = true
volume = 100                    # Percent. As loud as the sounds were made, below the volume of the loudspeaker
notification = "assets/ding.wav"
trash = "none"
```

- **There is a key for each event:** `question`, `warning`, `wrong` (something went wrong), `notification`, `plugged`, `unplugged`, `battery-low`, `trash` (it was emptied), `locked`, `unlocked`, `start` (you signed in) and `leave` (you sign out, restart or shut down).
- **Each has `"doma"`, `"none"` or a sound file in the profile.** If you choose a file somewhere else in Sounds and Multimedia, Doma copies it into `assets/`, as with a wallpaper. So it is in your repository, and comes back after a new installation.
- **A file is a WAV file of at most 10 seconds.** If it is gone or can't be read, Doma's own sound plays instead.
- [Design](DESIGN.md#sounds) says when Doma stays silent although something happens.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

## Power

What the lid and the keys do, the power mode, and what happens when the battery runs out:

```toml
[power]                     # While the computer is plugged in, and for what is the same anyway
lid = "sleep"               # Or "lock", "shut-down", "nothing"
mode = "balanced"           # Or "power-saver", "performance"
power-button = "ask"        # Or "sleep", "lock", "shut-down", "nothing"
moon-key = "sleep"          # The same
low-battery = 10            # Percent, up to 50, or "never". A balloon says so
when-low = "nothing"        # Or "sleep", "shut-down"
nearly-empty = 5            # Percent, up to 20, or "never". A question in front of everything
when-nearly-empty = "sleep" # The same as for when-low, one minute later
stop-charging-at-80 = false # Batteries that are rarely full last for more years

[power-on-battery]          # While it isn't plugged in
lid = "sleep"
mode = "power-saver"
darker = true               # The display is a little darker than you have set it
```

These are the values that count if the profile says nothing. **All of them belong to one computer,** because a desktop has no lid. What a computer doesn't have, such as a lid, a battery or the mode Performance, is ignored there.

- **`lid = "nothing"` leaves the computer on in a bag,** where it gets hot. Its display is off then. With another display plugged in, a closed lid only switches the laptop's own one off. If that other display goes while the lid is closed, the lid does what you have chosen, and also if you unplug the computer and have chosen something else for its battery. If a program from outside Doma sets `"nothing"`, [Doma asks you first](SECURITY.md#sensitive-settings).
- **The two warnings come once each,** and again only after the computer was plugged in. If it sleeps because of its battery and wakes up without being plugged in, it asks once more and sleeps a minute later.
- **`mode`** is up to power-profiles-daemon. `power-saver` is slower, `balanced` is fast when there is something to do, and `performance` is as fast as the computer can be. If a computer doesn't have the one that you have chosen, it runs as `balanced`. One without anything of the kind has no choice, and Control Panel says so. A mode that you choose in the taskbar counts only for now and isn't written here.
- **`stop-charging-at-80`** counts for all batteries of the computer. It uses the limits that UPower has for the computer, usually from 75% to 80%. With `false`, a limit that Windows or another Linux has left in the laptop is taken away. **Charge fully** ends once the battery is full, or when you unplug the computer the next time.
- **`darker`** makes the display darker by about a third when you unplug the computer, and as bright as before when you plug it in. If you have set the brightness yourself meanwhile, yours stays.
- **At 2%, the computer turns itself off,** whatever you have chosen. The system below Doma does that, and a message says so a few seconds before. So a warning at 1% or 2% never comes.
- **`lock` always asks for the password,** also if it is turned off otherwise.

## Several displays

In `hosts/<computer>/hardware.toml`, `main = true` in one `[[display]]` entry chooses the display for signing in and unlocking. Doma remembers it by name even when unplugged. Choosing another clears the previous mark. Moving displays takes effect live. The system also records the mode and scale of Main for startup, so a new choice or a change to those settings takes effect there after a rebuild and restart.

`Super+P` writes [what shows](DESIGN.md#several-displays) on the displays that are plugged in together to `hosts/<computer>/hardware.toml`, below the place of each one:

```toml
[projection]
"Example Beam 3 + eDP-1" = "duplicate"
"Example Office 27 2 + eDP-1" = "extend"
```

The names are the ones of the displays, in any order, with ` + ` between them. The values are `only-first`, `duplicate`, `extend` and `only-second`. Displays that aren't in the list are extended, except for those with `on = false`. A shortcut of your own does the same as `Super+P` with `do = "project"`.

## Mouse, touchpad and TrackPoint

```toml
[mouse]
left-handed = false         # Left and right change places, also on the touchpad and the TrackPoint
one-click = false           # One click opens files and folders, and pointing at one selects it
double-click = 400          # Milliseconds between the two clicks, from 200 to 900
speed = 0                   # From -10 to 10
acceleration = true
reverse-wheel = false       # Turning the wheel moves the page and not the scroll bar
pointer-size = "normal"     # Or "large" or "very-large"
ctrl-shows-pointer = false  # Pressing Ctrl twice shows where the pointer is

[touchpad]
on = true                   # The key of the touchpad writes this, too
off-with-mouse = false      # Off while a mouse is plugged in. A TrackPoint is no mouse
ignore-while-typing = true
speed = 0
tap = true                  # A tap is a click, one with two fingers the right button
right-button = "corner"     # The lower right one. Or "two-fingers": a press with two of them
page-follows-fingers = true # As on a phone. Otherwise the scroll bar follows, as with a wheel

[trackpoint]
on = true
speed = 0
middle-button = "scroll"    # Scrolls while it is held. Or "button"
```

These are the values that count if the profile says nothing. `mouse.speed`, `[touchpad]` and `[trackpoint]` belong to one computer, as in [Power](#power). The rest is the same on all of them, because the owner has the same hands everywhere.

- **A device that isn't there** is ignored, and one that is plugged in later is set up at once.
- **`pointer-size` counts for other apps, too.** Some of them follow only when they are started again, see [Design](DESIGN.md#mouse-properties).
- **`on = false` doesn't count for the last one:** while nothing else moves the pointer, the touchpad stays on, and without a touchpad the TrackPoint.
- **`one-click` and `double-click` count in Doma's own windows,** and `double-click` also for the titles of all windows. Other apps have their own settings for that.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

## The keyboard, the language and the formats

The layouts, the language and the time zone belong to the person:

```toml
[system]
language = "en_US.UTF-8"    # Of the apps. Doma itself is in English for now
formats = "de_DE.UTF-8"     # How numbers, times, dates, money and paper look. Without this line, as in the language
keyboard = "us,de(nodeadkeys)"
```

- **The first layout is the one for the passphrase of the disk** and for signing in. The desktop follows a change at once. The unlock screen is a part of the system, so it needs an activation in [Your changes](DESIGN.md#your-changes) and a restart. A layout without Latin letters, such as Greek, can't type every passphrase, and Keyboard Properties says so. If none of the layouts has Latin letters, English (US) is there behind them. One that nobody knows is left out at the start, and the others count.
- **The codes are those of xkeyboard-config,** with a variant in parentheses. Keyboard Properties has the whole list by name.
- **`language` and `formats` need an activation,** and apps have them when they are started again.

How the keys behave is in a table of its own, and all of it counts at once. These are the values if the profile says nothing:

```toml
[keyboard]
repeat-after = 400          # Milliseconds until a held key repeats, from 100 to 2000
repeats-per-second = 30     # From 1 to 60
num-lock = false            # On when a session begins
caps-lock = "capitals"      # Or "ctrl", "esc", "nothing"
next-layout = "super-space" # Or "left-alt-shift", "ctrl-shift", "caps-lock", "none"
show-layout = true          # The two letters in the taskbar, if there is more than one layout
```

A [shortcut](#shortcuts) of your own with `Super+Space` comes before the next layout. With `next-layout = "caps-lock"`, that key changes over, whatever `caps-lock` says, and writes capitals with Shift.

## Security

Doma asks before a few things happen, puts away what would start by itself, and looks through your files once a day. Each of these has a line that turns it off. If your profile says nothing, all of them are on:

```toml
[security]
doma-keys = true            # Firefox, SSH, Git and gh get their passwords and keys from Doma Keys
ask-for-root = true         # Asks before a program becomes root
new-projects = true         # Asks before a project of somebody else starts something
default-apps = true         # Asks before an app takes over a kind of link or file
nothing-by-itself = true    # After a restart, puts away what would start by itself and that you haven't allowed
keys-in-pushes = true       # Asks before a push takes a key or a password along
keys-in-files = true        # Looks once a day for keys that every program can read
known-holes = true          # Looks once a day for known holes in the packages of your projects
```

| Line | What it turns off | Counts |
| --- | --- | --- |
| `doma-keys` | What [Doma Keys](#doma-keys) does for Firefox, `ssh`, Git and `gh` | After a build |
| `ask-for-root` | [The window](SECURITY.md#becoming-root) for `sudo` and every other way to root | After a build |
| `new-projects` | [The window](SECURITY.md#projects-of-somebody-else), and the settings for Git, Claude Code, npm and pnpm that belong to it | After a build |
| `default-apps` | The question before an app takes over [a kind of link or file](#which-app-opens-a-file) | At once |
| `nothing-by-itself` | The look at the start of the computer for what [starts by itself](SECURITY.md#nothing-starts-by-itself) from your home folder | After a build |
| `keys-in-pushes` | [The look at each push](SECURITY.md#keys-in-a-push), for every project | At once |
| `keys-in-files` | The daily look for [keys that lie around](SECURITY.md#keys-that-lie-around) | At once |
| `known-holes` | The daily look for [known holes](SECURITY.md#known-holes-in-packages) | At once |

- **A box for each** is in Control Panel, in [Security Settings](DESIGN.md#security-settings), with one for [how old a package has to be](#how-old-a-package-has-to-be).
- **The first six are [sensitive settings](SECURITY.md#sensitive-settings).** A program from outside Doma can't turn them off without your yes.
- **Ask me when an app wants to change one of these** in [Default Programs](DESIGN.md#default-programs) writes `default-apps`.
- **Look once a day** in the windows [Keys in your files](DESIGN.md#keys-in-your-files) and [Known holes](DESIGN.md#known-holes) writes the last two.
- **[Protected files](SECURITY.md#protected-files) has a file of its own,** [`protected-files.toml`](#which-files-are-protected), because it is about one computer. `on = false` in there turns it off, and so does the box **Protect these files** in [its window](DESIGN.md#protected-files).
- **What you have answered isn't in here,** and neither is what was found. That is about files and projects of one computer, and stays there. It is in `~/.local/state/doma`, and what may start by itself is where only root can change it.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

### Doma Keys

```toml
[security]
doma-keys = true

[keys]
firefox = true
close-with-screen = true
```

All three are on, also if the lines are missing, and each needs a build and an activation. [Doma Keys](DOMA_KEYS.md) says what it does.

- **`security.doma-keys`** gives Firefox, `ssh`, Git and `gh` their passwords and keys from Doma Keys. Off, they work as on any other Linux. The window and the passwords of apps stay, because apps have no other place for them.
- **`firefox`** is only the add-on in Firefox.
- **`close-with-screen`** closes Doma Keys when the screen locks. Off, it stays open until you sign out, and whoever takes over the computer meanwhile gets everything out of its memory. It is one of the [sensitive settings](SECURITY.md#sensitive-settings), too.

## How old a package has to be

Cargo and other tools for programmers only choose versions that have been [public for a few days](SECURITY.md#no-package-younger-than-7-days).

```toml
[packages]
minimum-days = 7            # From 0 to 365. 0 turns it off

[packages.exceptions]       # For Cargo: a version that may be younger, and why
"zbus@6.10.0" = "Fixes a known hole"
```

- **`minimum-days`** needs a build. The value here is the one that counts if the profile says nothing. Taking fewer days than before is a [sensitive setting](SECURITY.md#sensitive-settings). [Security Settings](DESIGN.md#security-settings) in Control Panel has a field for it.
- **`exceptions`** count at once. You or an agent can write one with a command, and then take the version:

  ```sh
  doma profile set packages.exceptions.zbus@6.10.0 'Fixes a known hole'
  cargo update zbus --precise 6.10.0
  ```

- **An old exception does no harm.** Once the version is old enough, the line makes no difference, and you can delete it.
- **The other tools don't read the exceptions.** Security has [the option for each](SECURITY.md#no-package-younger-than-7-days).

([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

## Files in your repository

A profile can hold files from your home folder, too. Every file or folder has two switches: whether it is included, and whether it is encrypted.

```toml
[files]
"~/test.txt" = { include = true }
"~/.aws/credentials" = { include = true, encrypted = true }
"~/Projects/film" = { include = true }
"~/Projects/film/contract.pdf" = { include = false }
```

| In the profile | In your repository | After a new installation |
| --- | --- | --- |
| Not listed | No | Gone, unless your backup has it |
| `include = true` | As it is | Back |
| `include = true, encrypted = true` | Encrypted | Back, once your recovery key has opened it |

Nothing in your home folder is included until you say so. The repository is private, and still the Git host and everybody with your account there can read an included file. If that is too many, such as for personal notes, encrypt it. Passwords you enter in Control Panel, such as those for Wi-Fi, are always encrypted.

In Explorer, the switches are called **Include in repository** and **Encrypted**. In a terminal:

```sh
doma include ~/test.txt
doma include --encrypted ~/.aws/credentials
doma exclude ~/Projects/film/contract.pdf
```

**How an included file behaves**

- **It stays an ordinary file.** You edit it with any program. **Your changes** shows the change, and you commit it like any other. The file also survives every restart.
- **It travels with commits.** A new installation has it again. Nothing syncs in the background.
- **Its history stays.** If you exclude or encrypt it later, earlier commits still contain it as it was.
- **It should be small.** Git keeps every version of a file, and every Git host has its limits. Doma warns about files over 10 MB, and you decide.

**Rules for folders and names**

- **The closest entry wins.** A folder's entry counts for everything in it, hidden files included, and for whatever you put into it later. A file inside can have an entry of its own.
- **Explorer keeps the entries up to date** when you move or rename something. Other programs, such as `mv`, don't know about them.
- **A [protected file](PROTECTED_FILES.md#in-your-repository) needs a click in Explorer,** and then only an encrypted copy goes along. An entry alone copies nothing, also one for a folder around it. **Your changes** says what stays out. A program on this computer that reads its key can open that copy.
- **A symbolic link is only a link.** It never brings the file behind it along.
- **A folder that is a Git repository itself** is stored as plain files, without its history. Git would otherwise store only a reference, and the folder would arrive empty.
- **Entries don't travel in time.** Going to an older version in [History](DESIGN.md#history) never changes one.

([Proposed](DECISIONS.md#filled-in-by-these-docs): these rules, the commands and where the files are)

## Imports and assets

Doma reads `doma.toml` at the root of the source, unless you name another entry point. A longer profile can be split up:

```toml
imports = ["shortcuts.toml"]
```

- Imported files and assets are looked up relative to the file that names them.
- Lists from several files are joined. Any other setting may appear in only one file, so there is no order to remember.
- A click changes the file that already holds the setting. New settings go into `doma.toml`.

Doma refuses a profile when an input is missing, when imports form a cycle, or when a path leaves the source root, including through a symbolic link. This happens before anything on your computer changes.

## Snapshots

A snapshot is a frozen copy of everything that decides the result. Its ID covers:

- the schema version and the entry point
- the profile and its assets
- the Doma source
- the [locked Nix inputs](https://nix.dev/manual/nix/stable/command-ref/new-cli/nix3-flake.html)

Branches are pinned to a commit and downloaded files to a hash of their content. If any part changes, the ID changes. What you activate is what you reviewed. Doma compares the two and refuses anything else.

When you choose a Doma build from a folder, Doma remembers its path on this computer beside the snapshot. A review that opens again after a restart still points to that folder, even if another folder holds the same files. The path stays out of the profile and the snapshot itself.

Included files aren't part of a snapshot, because they don't change the system. They come with the repository. A snapshot is always for one computer: only that computer's settings, assets and pinned versions. The hardware settings stay outside. A system generation is a snapshot plus the hardware settings of the computer it runs on, and you approve both together.

## How Doma edits a profile

- **One writer.** The GUI and the `doma profile` command go through the same service.
- **Small edits.** A click changes only the lines it has to. Comments, order and spacing stay. Lists are written one entry per line, so a new app is one added line.
- **No lines for nothing.** Whoever tries a power mode or a screen saver and goes back to the first one has nothing to commit: in `away`, `power`, `screen-saver` and the sections for the battery, Doma writes no line for what counts anyway. A line that you wrote yourself stays, and so does one with a comment.
- **Whole files.** An edit replaces the file in one step, so a crash never leaves half a profile.
- **Your edits count.** If the file changed since Doma read it, Doma reads it again before writing.

Errors name the place and suggest a fix:

```text
doma.toml:7: unknown key "wallpapper" in [appearance]. Did you mean "wallpaper"?
```

## When the format changes

- `schema` is required, and an unknown key is an error. A typo never goes unnoticed.
- A setting that Doma no longer has isn't a typo. Its line in an older profile does nothing, and can stay or go: `public` in `[git]`, for the repository of what somebody shared, and the switch for an SSH server.
- A newer Doma can upgrade an older profile. The upgrade is a change like any other, which you review and commit.
- An older Doma never edits a newer profile. This matters after you boot an earlier version: the session then uses the copy recorded in that generation and says so. Kept folders are still there, because the [folder helper](ARCHITECTURE.md#what-goes-through-a-build) has a list of its own.
