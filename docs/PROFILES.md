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

Three clicks, three small changes. A picture that comes with Doma is only a name, because every computer with Doma has it. One of your own is copied to `assets/`, so that it goes along to your other computers. The copy goes away again when no setting names it any more. What you put into `assets/` yourself stays.

- **`build`** names the Doma build the profile was made with: a release, or the address of a repository with a branch, release or commit, such as `https://github.com/mira/doma#main`.
- **`apps`** lists packages by their name in nixpkgs. Blender's version isn't here. It follows from the locked package set, which only an update changes.
- **`services`** are switches that the Doma build offers. `tailscale` turns on the private network, and `tailscale-incoming = false` lets no other device of it connect to this computer. Signing in isn't part of a profile, and neither is what you choose there, such as an exit node.
- **`service-start`** says how a service of systemd starts, if not as it comes: `docker = "never"`, `"when-needed"` or `"by-itself"`. The name is that of systemd without `.service`. One that never starts is masked, so nothing else can start it either. Without its line, it is as before. A build refuses this for what the computer can't start or be repaired without. [Services](DESIGN.md#services) writes it.
- **`[printing]`** has `drivers`, a list for printers that need one: `brlaser`, `epson-escpr`, `epson-escpr2` and `splix`. They only count while `services.printing` is on. The printers themselves aren't in a profile, because they belong to a place.

## What is in the repository

```text
doma.toml                       what all your computers have in common
flake.lock                      exact versions of every input, including the Doma build
*.toml                          optional parts, imported by doma.toml
assets/                         the wallpaper and other files the profile needs
home/                           files you included from your home folder
secrets/                        encrypted files and passwords. Never shared
hosts/thinkpad/doma.toml        what is different on the computer named thinkpad
hosts/thinkpad/hardware.toml    its disks, displays and drivers. Never shared
hosts/thinkpad/...              its own assets/, home/ and secrets/, if it has any
```

There is no Nix code in here. Doma generates the small flake that reads a profile, so it [never comes from someone else](DECISIONS.md#no-code-in-a-profile).

A single `doma.toml` without a lock file uses the versions that its Doma build was released with.

## Several computers

One profile can hold all your computers. What they have in common is in `doma.toml`. What is different on one of them is in its own folder:

```toml
# hosts/desktop/doma.toml
[software]
apps = [
  "blender",
]
```

```toml
# hosts/thinkpad/doma.toml
[appearance]
wallpaper = { file = "assets/harbor-small.jpg", fit = "fill" }
```

Here, Blender is only on the desktop, because the laptop is too slow for it. The laptop has a smaller wallpaper for its smaller screen. Everything else is the same on both.

- **Lists add up.** The desktop has the shared apps and Blender. Shortcuts, folders to keep and [files](#files-in-your-repository) work the same way.
- **Everything else is replaced.** The laptop shows its own wallpaper instead of the shared one. A shortcut on the same keys counts as the same setting, so the computer's own one wins.
- **Nothing is subtracted.** If one computer shouldn't have an app, the app isn't in `doma.toml` but in the files of the computers that do have it. Doma moves such entries for you.
- **The folder has the computer's name,** which is also its hostname. You choose it when you install Doma, and can change it in Control Panel.
- **All computers use the same versions,** because there is one `flake.lock`.

Each computer builds its own system, so a change for the laptop rebuilds nothing on the desktop. ([Proposed](DECISIONS.md#filled-in-by-these-docs): the folders and these rules)

**Sharing a profile is a choice.** You can also give each computer a profile and a repository of its own. That keeps them apart: neither can change the other's setup or read its secrets. A profile with a single computer has everything in `doma.toml`, and Doma never asks where a setting belongs.

## What comes from where

On a new computer, the profile brings back your setup. Other things have other sources, unless you [take everything along](SHARING.md#moving-to-a-new-computer).

| What you need | Where it comes from |
| --- | --- |
| Apps, versions, services, desktop settings and folders to keep | The selected profile, its assets and locked inputs |
| Disk layout, device settings and machine identity | Local setup on the new computer |
| Files you included | The profile repository |
| Encrypted files and passwords | The profile repository, once [another computer or the recovery key](SECURITY.md#secrets) opens them |
| Sign-ins, such as those of a browser or Tailscale | A fresh sign-in |
| All other files and app data | Your backups |

## Three questions about every setting

Each setting declares three things. The rest of Doma relies on them: exports read the scope, the profile service reads the storage and activation.

| Question | Declared as | Values |
| --- | --- | --- |
| Who may receive it? | Scope | `system` goes along when you share. `private` is for all your computers and `host` for one of them, so neither is ever shared |
| Where is it written? | Storage | `profile` (a `doma.toml`), `host` (the other files of one computer), encrypted `secret`, or `local` state outside Git |
| When does it take effect? | Activation | `immediate`, `live`, `rebuild` or `reboot` |

A setting that declares no scope can't be exported.

| Setting | Scope | Storage | Activation |
| --- | --- | --- | --- |
| Keyboard shortcuts, night light, wallpaper, folders in the Start menu, which app opens a file, when the picture comes and the password is needed, the screen saver | `system` | `profile` | `live` |
| When the displays switch off and the computer sleeps, lid, power button, power mode and battery | `host` | `profile` | `live` |
| Speed of the mouse, everything about the touchpad and the TrackPoint | `host` | `profile` | `live` |
| Whether one click opens files | `system` | `profile` | `live` |
| Left-handed, acceleration, direction of the wheel, speed of a double-click, size of the pointer, `Ctrl` twice | `private` | `profile` | `live` |
| Which photos the screen saver shows | `private` | `profile` | `live` |
| Apps, services and how they start, drivers for printers | `system` | `profile` | `rebuild` |
| Kernel | `system` | `profile` | `reboot` |
| Folders to keep | `system` | `profile` | `live` |
| What may go at a restart without a warning | `private` | `profile` | `live` |
| Time zone, and whether the time comes from the internet | `private` | `profile` | `live` |
| Display layout | `host` | `host` | `live`, with a countdown |
| [What several displays show](#several-displays) | `host` | `host` | `live` |
| How long earlier versions and cleared files stay | `private` | `profile` | `live` |
| Volume, brightness | `host` | `local` | `immediate` |
| Wi-Fi passwords and other credentials you want on every computer | `private` | `secret` | `rebuild` |
| Signed-in sessions, the sign-in to Tailscale and what you choose there, paired devices, your password | `private` | `local` | `immediate` |
| Included files | `system` | `profile`, in `home/` | `live` |
| Encrypted files | `private` | `secret` | `live` |
| The SSH key for your Git host | `private` | `local` | `immediate` |
| Your account name | `private` | `profile` | `rebuild` |
| Your name and your picture | `private` | `profile` | `rebuild` and `live`. The sign-in and the lock screen have both at once. A photo is a [file](#a-photo-of-your-own) |

A clean root would forget your password at every boot. Its hash is therefore kept in persistent storage, and never in the profile.

### A photo of your own

The picture beside your name can be a photo. It is no setting: if the profile has a file `assets/account-photo.png`, that is the photo. In a profile that still has several computers, `hosts/<name>/assets/account-photo.png` is that of one of them. No line in `doma.toml` names it.

- **An older Doma still opens the profile.** It refuses values that it doesn't know, so there is none. `picture` keeps the drawing that was chosen before, and an older Doma shows that.
- **It is small.** Doma keeps only the square in its middle, 256 by 256 pixels or less, which is enough for any display. The photo that you chose stays where it is. When and where it was taken isn't in the copy.
- **It is in your private repository without encryption,** as your name is, so that it is back once you restore your setup. Once you take it away, earlier versions still have it.
- **Going back in History leaves it as it is,** as it does with your name and the drawing.

For the sign-in, Doma's profile service puts the pixels beside your name in persistent storage, see [Security](SECURITY.md#pictures-from-strangers).

The time zone is used before you sign in, too, when nobody can read your profile yet. So the last one that counted is kept in persistent storage, together with the switch for the time from the internet. The date and time that you set by hand aren't a setting. They are only on the clock of that computer.

## Folders to keep

An entry under `[keep]` makes a folder survive restarts, along with everything in it. A folder without its own rule is `inherited` when a folder above it has one, and `temporary` otherwise.

| Rules in the profile | Folder | State |
| --- | --- | --- |
| None | `~/Sample` | `temporary` |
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
- Going to an older version in [History](DESIGN.md#history) never removes an entry. Neither does [getting changes](ARCHITECTURE.md#getting-changes-from-your-other-computers) from another computer.

### What a new profile keeps

A new profile starts with a set of these entries, so that nobody loses work to a clean start:

- **Personal folders:** Desktop, Documents, Downloads, Music, Pictures and Videos
- **App settings, data and sign-ins:** `~/.config`, `~/.local/share`, `~/.local/state`, `~/.ssh` and `~/.gnupg`

They are ordinary entries that you can see. ([Proposed](DECISIONS.md#filled-in-by-these-docs), like the exact list)

### What is kept without an entry

The image of 0.1.0 made profiles with the personal folders alone. Firefox forgot its sign-ins at every restart, and nobody would guess which folder that is about. So Doma itself knows what belongs to apps, and a profile doesn't have to say it:

| What | At a restart |
| --- | --- |
| The five folders for app settings, data and sign-ins above | Kept, with or without an entry |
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

Doma erases what is in there without a warning. **Don't warn again** puts a folder or file there, and **Keep after restart** takes it out. An entry under `folders` counts before one under `temporary`. To let a folder of apps go by hand, taking it out of `folders` isn't enough: it also has to be under `temporary`.

### What nobody knows

Some apps store their data somewhere else, such as `~/.thunderbird`. To make sure you don't find out too late, Doma lists the temporary folders and files that are new before every restart, and in [Control Panel](DESIGN.md#control-panel) under **Storage**. In both places, one click keeps a folder, or stops the warnings about it.

## Shortcuts

A `[[shortcut]]` has `keys` and one thing to do:

| Key | What happens | Example |
| --- | --- | --- |
| `open` | Opens an app: one of Doma's own, or one from `apps` | `open = "explorer"` |
| `run` | Runs a shell command | `run = "notify-send Tea"` |
| `do` | Does something with the desktop itself | `do = "maximize-window"` |

Doma's own apps are `explorer`, `changes`, `settings`, `software`, `updates`, `history`, `search`, `share`, `about`, `devices`, `events`, `printers`, `services`, `tasks`, `calculator`, `minesweeper`, `solitaire`, `notepad`, `paint`, `terminal` and `viewer`. `about` is System Properties, `viewer` is Picture Viewer, `devices` is Device Manager, `events` is Event Viewer, `printers` is the folder Printers, and `tasks` is Task Manager. With `do`, a shortcut can `lock`, take a `screenshot`, `close-window`, `next-window`, `minimize-window`, `maximize-window` and move the window to the `other-display`. The value `nothing` turns off a shortcut that Doma has [from the start](DESIGN.md#windows).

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

## Which app opens a file

**Open with** in Explorer can count for once or for always. A choice for always is one line for each kind of file:

```toml
[open-with]
"text/plain" = "terminal"
"image/png" = "gimp"
"application/vnd.ms-excel" = "org.gnumeric.gnumeric"
```

- **The kind is a [MIME type](https://www.iana.org/assignments/media-types/media-types.xhtml),** because file managers and browsers on every Linux go by them. `text/plain` also counts for other files with text in them, such as `.toml`, unless they have a line of their own.
- **The app is named by its desktop file,** as in the [Start menu](#the-start-menu).
- **An app that isn't on this computer is no mistake.** The next one that can open the file takes over there.
- **Other programs follow,** such as Firefox. Doma writes the choices to `~/.config/doma-mimeapps.list`, which counts before `~/.config/mimeapps.list` in a session of Doma. What you or other programs write into the second one stays, and counts for every kind that isn't in your profile. ([The standard](https://specifications.freedesktop.org/mime-apps-spec/latest/) for both files)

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

Display Properties and Power Options change them, and so does the command: `doma profile set --here away.displays-off 20`. The times for the displays and for sleeping belong to one computer each, and the other two are the same on all of them unless you say otherwise. ([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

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

- **Everything from `photos` on is only for `shows = "photos"`.** It is one picture, or a folder with pictures. Which one it is stays private: it is never shared, and a profile from somebody else can't show your photos.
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
- **Each has `"doma"`, `"none"` or a sound file in the profile.** If you choose a file somewhere else in Sounds and Multimedia, Doma copies it into `assets/`, as with a wallpaper. So your other computers have it, too, and it comes along in a share.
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

These are the values that count if the profile says nothing. **All of them belong to one computer,** because a desktop has no lid. With several computers, each has its own in `hosts/<name>/doma.toml`, `doma profile set` needs `--here` or `--only`, and they are never shared. What a computer doesn't have, such as a lid, a battery or the mode Performance, is ignored there. **As long as there is a single computer,** its settings are in `doma.toml` like everything else. So they are what a second computer begins with, until you change them there.

- **`lid = "nothing"` leaves the computer on in a bag,** where it gets hot. Its display is off then. With another display plugged in, a closed lid only switches the laptop's own one off. If that other display goes while the lid is closed, the lid does what you have chosen, and also if you unplug the computer and have chosen something else for its battery. If a program from outside Doma sets `"nothing"`, [Doma asks you first](SECURITY.md#sensitive-settings).
- **The two warnings come once each,** and again only after the computer was plugged in. If it sleeps because of its battery and wakes up without being plugged in, it asks once more and sleeps a minute later.
- **`mode`** is up to power-profiles-daemon. `power-saver` is slower, `balanced` is fast when there is something to do, and `performance` is as fast as the computer can be. If a computer doesn't have the one that you have chosen, it runs as `balanced`. One without anything of the kind has no choice, and Control Panel says so. A mode that you choose in the taskbar counts only for now and isn't written here.
- **`stop-charging-at-80`** counts for all batteries of the computer. It uses the limits that UPower has for the computer, usually from 75% to 80%. With `false`, a limit that Windows or another Linux has left in the laptop is taken away. **Charge fully** ends once the battery is full, or when you unplug the computer the next time.
- **`darker`** makes the display darker by about a third when you unplug the computer, and as bright as before when you plug it in. If you have set the brightness yourself meanwhile, yours stays.
- **At 2%, the computer turns itself off,** whatever you have chosen. The system below Doma does that, and a message says so a few seconds before. So a warning at 1% or 2% never comes.
- **`lock` always asks for the password,** also if it is turned off otherwise.

## Several displays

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

These are the values that count if the profile says nothing. `mouse.speed`, `[touchpad]` and `[trackpoint]` belong to one computer, as in [Power](#power). The rest is the same on all of them, because the owner has the same hands everywhere. Of all this, only `one-click` is shared with somebody else.

- **A device that isn't there** is ignored, and one that is plugged in later is set up at once.
- **`pointer-size` counts for other apps, too.** Some of them follow only when they are started again, see [Design](DESIGN.md#mouse-properties).
- **`on = false` doesn't count for the last one:** while nothing else moves the pointer, the touchpad stays on, and without a touchpad the TrackPoint.
- **`one-click` and `double-click` count in Doma's own windows,** and `double-click` also for the titles of all windows. Other apps have their own settings for that.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the names of the keys)

## The keyboard, the language and the formats

The layouts, the language and the time zone belong to the person, so they never go along when somebody else gets the setup:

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

## Files in your repository

A profile can hold files from your home folder, too. Every file or folder has two switches: whether it is included, and whether it is encrypted.

```toml
[files]
"~/test.txt" = { include = true }
"~/.aws/credentials" = { include = true, encrypted = true }
"~/Projects/film" = { include = true }
"~/Projects/film/contract.pdf" = { include = false }
```

| In the profile | In your repository | On your other computers | When you [share](SHARING.md#5-share) | When you [try](SHARING.md#2-try) a desktop |
| --- | --- | --- | --- | --- |
| Not listed | No | No | Stays behind | Can't be read |
| `include = true` | As it is | Yes | Goes along | Can be read |
| `include = true, encrypted = true` | Encrypted | Yes | Stays behind | Can't be read |

Nothing in your home folder is included until you say so. If others shouldn't see an included file, such as personal notes, encrypt it. Passwords you enter in Control Panel, such as those for Wi-Fi, are always encrypted.

In Explorer, the switches are called **Include in repository** and **Encrypted**. In a terminal:

```sh
doma include ~/test.txt
doma include --encrypted ~/.aws/credentials
doma exclude ~/Projects/film/contract.pdf
```

**How an included file behaves**

- **It stays an ordinary file.** You edit it with any program. **Your changes** shows the change, and you commit it like any other. The file also survives every restart.
- **It travels with commits.** Another computer gets it with [**Get changes**](ARCHITECTURE.md#getting-changes-from-your-other-computers). Nothing syncs in the background.
- **You choose the computers,** as you do for an app. A large folder can stay on the desktop.
- **Its history stays.** If you exclude or encrypt it later, earlier commits still contain it as it was.
- **It should be small.** Git keeps every version of a file, and every Git host has its limits. Doma warns about files over 10 MB, and you decide.

**Rules for folders and names**

- **The closest entry wins.** A folder's entry counts for everything in it, hidden files included, and for whatever you put into it later. A file inside can have an entry of its own.
- **Explorer keeps the entries up to date** when you move or rename something. Other programs, such as `mv`, don't know about them. Before you share or try anything, Doma therefore names every entry whose file is gone.
- **A symbolic link is only a link.** It never brings the file behind it along.
- **A folder that is a Git repository itself** is stored as plain files, without its history. Git would otherwise store only a reference, and the folder would arrive empty.
- **Entries don't travel in time.** Going to an older version in [History](DESIGN.md#history) never changes one. A Doma that can't read them shares no files.
- **Names can give something away too.** A share lists only the files that go along. It names folders to keep only if every Doma starts with them, if they are hidden ones where apps store their data, or if they are included without encryption.

([Proposed](DECISIONS.md#filled-in-by-these-docs): these rules, the commands and where the files are)

## Imports and assets

Doma reads `doma.toml` at the root of the source, unless you name another entry point. A longer profile can be split up:

```toml
imports = ["shortcuts.toml"]
```

- Imported files and assets are looked up relative to the file that names them.
- Lists from several files are joined. Any other setting may appear in only one file, so there is no order to remember. The files of [single computers](#several-computers) are the exception.
- A click changes the file that already holds the setting. New settings go into `doma.toml`, or into the computer's own file if they are only for this one.

Doma refuses a profile when an input is missing, when imports form a cycle, or when a path leaves the source root, including through a symbolic link. This happens before anything on your computer changes.

## Snapshots

A snapshot is a frozen copy of everything that decides the result. Its ID covers:

- the schema version and the entry point
- the profile and its assets
- the Doma source
- the [locked Nix inputs](https://nix.dev/manual/nix/stable/command-ref/new-cli/nix3-flake.html)

Branches are pinned to a commit and downloaded files to a hash of their content. If any part changes, the ID changes. What you activate is the desktop you previewed, with your own account, language, keyboard, time zone and lists of files in it. Doma compares the rest and refuses anything else.

Included files aren't part of a snapshot. They travel next to it, because they don't change the system. So a profile you open has a name with two parts: the ID, and a hash that stands for where it came from and which files came along. **Try**, **Save Profile As…** and **Use on This Machine** take exactly the files you looked at, or tell you what has changed since. A snapshot is always for one computer: what all have in common and what is different on this one, already put together. The hardware settings stay outside. A system generation is a snapshot plus the hardware settings of the computer it runs on, and you approve both together.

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
- A setting that Doma no longer has isn't a typo. Its line in an older profile does nothing, and can stay or go.
- A newer Doma can upgrade an older profile. The upgrade is a change like any other, which you review and commit.
- An older Doma never edits a newer profile. This matters after you boot an earlier version: the session then uses the copy recorded in that generation and says so. Kept folders are still there, because the [folder helper](ARCHITECTURE.md#what-goes-through-a-build) has a list of its own.
