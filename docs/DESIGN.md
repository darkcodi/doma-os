# Design

How Doma looks, what its apps do and what they say. [Architecture](ARCHITECTURE.md) covers what happens underneath.

## First, the design gets chosen

**The owner has approved a design.** It is called Workshop, and it is in [`design/`](../design/README.md). That was the first step of the [roadmap](ROADMAP.md#m0-design-and-foundations), and no code for Doma's interface was written before it.

Agents prepared five designs as clickable mocks. They are web pages that open in any browser, and contain none of Doma's own code. The owner picked one of them, and the approval is recorded in [Decisions](DECISIONS.md#the-product). A later change to the look goes the same way: into the mock first, and into the code once the owner has approved it. The mock's colors, sizes, fonts, icons and wallpapers are data in [`crates/look`](../crates/look).

**What a design had to get right**, and what a change to it must keep:

- It has the spirit of BeOS and [Haiku](https://i18n.haiku-os.org/userguide/data/export/docs/userguide/en/gui.html): yellow tabs, compact controls, spatial folders and a Deskbar.
- It isn't a pixel-perfect copy. Modern touches and small deviations are welcome. [Olo](https://github.com/benmyles/olo) is the best example of that balance.
- It is not a modern Linux desktop with a Haiku theme on top.
- There is one look, and no dark mode.

**What every mock showed**, so that the designs could be compared:

1. The desktop, with Deskbar, a few windows and a stack of tabs
2. Files, with two folders open, kept, temporary and included items, and the right-click menu
3. Search, open over the desktop
4. Software, with the question which computers should have Blender
5. The tray with changes waiting, and History
6. Settings
7. A preview of someone else's desktop
8. The greeter, the lock screen and the welcome window
9. A third-party app in Doma's frame

Clickable means that windows move, menus open, and the README's example works from **Install** to **Push**.

The rest of this page says what the apps do. The sketches show what is in a window. How it looks is in the mock. The sketches, the words on screen and the details of **Stop keeping**, **Try** and **History** are [proposed](DECISIONS.md#filled-in-by-these-docs).

## How it should feel

- **Everyday changes are immediate.** Drag a second monitor to the left of your laptop and the layout changes at once. Night light, wallpaper and volume respond without a system rebuild. The keys for the volume and the brightness show their slider for a moment, at the bottom of the display, and typing goes on meanwhile. The keys for play, pause, stop and the next or previous track are for the app that is playing, or the one that did last. All of them also work on the lock screen.
- **Slow changes say where they stand.** Installing an app needs a build. The tray shows it as pending until you activate it.
- **Risky changes undo themselves.** If you don't confirm a new display layout in time, the previous one comes back.
- **Nothing disappears by surprise.** Files shows which folders won't survive a reboot, before the reboot.
- **Words are plain.** Apps are called **Files**, **Settings** and **Software**. Nix vocabulary stays out of the interface.

## The look

The greeter, lock screen, Deskbar and apps share one design.

| Element | What makes it Doma |
| --- | --- |
| Logo | Three houses on one street: blue, yellow and red. *Дома* is Russian for "houses". Small, they have no windows |
| Window tab | Yellow on the active window, and only as wide as its title. Third-party apps get one too |
| Folders | Spatial. Each folder opens in its own window and remembers its place and size |
| Deskbar | One small bar with the running apps, the tray and the clock |
| Controls | Compact, so a window shows its content and little else |
| Colors, fonts and spacing | Data in one small file that comes with Doma. Changing it never needs a compiler |

```text
┌──────┐                                     ┌────────────────┐
│ Home │                                     │ Doma           │
├──────┴──────────────────────────┐          ├────────────────┤
│ File  Edit  Window              │          │ Files          │
├─────────────────────────────────┤          │ Blender        │
│ Documents   Kept                │          ├────────────────┤
│ Projects    Kept        In repo │          │ 3 changes      │
│ Scratch     Temporary           │          │          14:05 │
└─────────────────────────────────┘          └────────────────┘
      ┌──────────┐
      │ Projects │
      ├──────────┴──────────────────────┐
      │ File  Edit  Window              │
      ├─────────────────────────────────┤
      │ sketches  Kept with Projects    │
      └─────────────────────────────────┘
```

## Windows

As in Haiku, there are workspaces, and windows stack: drag the tab of one window onto the tab of another, and they become a group. Tiling can come later.

Every window has Doma's tab. Doma asks apps that draw their own title bar to hide it. An app that doesn't listen shows both.

## Search

Tap `Super` and type. Search finds:

- apps, whether they are running or not
- open windows
- commands in the menus of the app in front
- settings, which open at the right place
- files and folders
- the result of a sum

`Return` opens the first match. `Esc`, another tap or a click elsewhere puts Search away. [Olo's command palette](https://olo-desktop.com/assets/manual) is the model.

The Deskbar menu lists all apps too, for people who would rather look than type.

## The apps

### Files

**Kept or temporary.** Files shows for every folder whether it survives a reboot.

| Files shows | Meaning | Value in tests |
| --- | --- | --- |
| Temporary | Gone after the next reboot | `temporary` |
| Kept | Has its own rule in the profile | `persistent` |
| Kept with Projects | A parent folder, here Projects, has the rule | `inherited` |

To keep a folder:

1. Right-click it and choose **Keep after reboot**.
2. Doma copies the existing files into persistent storage and verifies them. The folder shows its progress.
3. Doma switches over to the verified copy, and the folder shows **Kept**.
4. The tray shows one new change: the rule. The files themselves never go into Git.

A folder that is already kept with its parent doesn't get a second rule. **Stop keeping** removes the rule and says when the files will go: the folder stays until the next reboot, and is temporary from then on.

**In your repository.** Nothing in your home folder is in your repository until you put it there. Right-click a file or folder for two switches:

- **Include in repo** adds it. Your other computers get it, and it goes along when you [share](SHARING.md#5-share). A desktop you [try](SHARING.md#2-try) can read it, too.
- **Encrypted** makes sure that only your own computers can read it. It then stays behind when you share.

If a file looks like it holds keys or passwords, Doma suggests encrypting it. If you have several computers, Doma asks which ones should have the file, as it does for an app. Files shows **In repo** or **Encrypted** next to such files, and **Earlier versions** in the same menu brings back an older one. [Profiles](PROFILES.md#files-in-your-repository) has the details, and the commands for a terminal.

You have the last word, even about your SSH keys.

**Cleared away.** Forgot to keep something? Temporary files from earlier boots stay on the disk for 7 days, unless you change that in Settings. Files lists them under **Cleared away**, where you can bring them back or erase them now.

### Settings

A change counts for all your [computers](PROFILES.md#several-computers), unless you choose **Only on this computer**. The setting then says so, and **Same as the others** takes it back. Displays always belong to one computer. With a single computer, none of this appears.

| Page | What you set |
| --- | --- |
| Wi-Fi, Bluetooth | Networks and devices, and whether a password is included in your repository, where it is always encrypted |
| Displays | Layout, resolution and night light. After how long displays switch off and the session locks when nobody is there: 10 and 15 minutes at first, and each can be turned off |
| Appearance | The wallpaper |
| Shortcuts | Which keys open or do what |
| Services | Switches for what runs in the background, such as printing |
| Storage | How long earlier versions stay, and how long temporary files of earlier boots stay. Both start at 7 days |
| Computers | The names of your computers and what is different on each. Whether this one gets changes by itself, which is off at first. Here you also remove a computer you no longer have |
| Git | The addresses of your private profile repository and of the public one for sharing, and the SSH key that opens them. Doma creates a key, and you can choose another. If strangers can read the private one, Doma warns you before the first push |

Moving a display applies the new layout at once and starts a countdown. Without a confirmation, the previous layout returns, so a layout you can't see is never a trap.

### Software

Software offers everything in nixpkgs. Well-known apps come first, with a title and an icon.

1. Find Blender and choose **Try**. It runs in a temporary session: it can open your files, but its own settings are thrown away when you close it. Your profile doesn't change.
2. Choose **Install** to keep it. If you have several computers, Doma asks which ones should have it. All of them are ticked at first.
3. Doma adds Blender to the profile and builds the change. It asks before activating it.

```text
┌─────────────────┐
│ Install Blender │
├─────────────────┴──────────────────┐
│ On which computers?                │
│                                    │
│   [x] desktop    This one          │
│   [ ] thinkpad                     │
│                                    │
│            [ Cancel ]  [ Install ] │
└────────────────────────────────────┘
```

You can install an app on your laptop from your desktop. It arrives there once the laptop [gets the changes](#the-tray), so the laptop can be switched off in the meantime. **Remove** works the same way in reverse. [Yukimi](https://sekka.computer/yukimi/) is good prior art for what Software does, though not for its look.

### Updates

Updates checks for security fixes and tests new versions of what you have. If you don't like an update, the version before it is two clicks away in [History](#history). Computers that share a profile use the same versions, so an update on one reaches the others with their next **Get changes**.

Which new Doma is offered depends on [where yours comes from](SHARING.md#where-doma-comes-from). For a branch on GitHub, Updates says what was added: the title of the newest commit, and how many more there are.

Some updates need a restart, such as a new kernel. Updates, About Doma, Software and the tray say so before you choose **Activate**, and why. Such an update changes nothing until you restart. All others are active at once.

If nobody has uploaded [the finished programs](ARCHITECTURE.md#finished-programs) of a newer Doma, Updates and About Doma say: *There are newer changes, but their finished programs aren't there yet.* You can wait, or choose **Update** and let your computer compile Doma, which takes long.

### History

History shows how your desktop got here. Every commit is a version. It shows its message, the computer it came from and what it changed, in plain words. Open History from the tray.

1. Click a version. History shows what would change, and whether that works right away or needs a restart.
2. Choose **Go to this version**, and the desktop changes while you watch. **Back** and **Forward** move one version at a time.

```text
┌─────────┐
│ History │
├─────────┴──────────────────────────────────────────┐
│ [ Back ]  [ Forward ]                              │
│                                                    │
│   Today    Set up my animation studio      current │
│   Today    Warmer night light           right away │
│ > Monday   Firefox and printing         right away │
│   Monday   System update                   restart │
│                                                    │
│ Firefox and printing                               │
│ Going there removes Blender and its shortcut.      │
│             [ Show diff ]   [ Go to this version ] │
└────────────────────────────────────────────────────┘
```

Going back is a visit. Newer versions stay on the timeline, and the tray says which one you are looking at. From there:

- **Return** takes you back to where you were.
- **Keep this version** makes it the current one, as a new commit on top.

Changes you hadn't committed become a version of their own before you leave, so you can return to them too. If you change a setting during a visit, Doma asks whether to keep this version first.

Earlier versions stay on the disk for 7 days, unless you change that in Settings, and the one before the current version always stays. Older ones remain on the timeline. Going there takes longer, because Doma has to download or build them again.

Some things stay as they are, whichever version you visit:

- **Your files and the data of your apps.** An older app can meet data from its newer version, and some won't open it. Firefox is one of them. History names the apps that would become older.
- **Your choices about files.** A folder you keep today stays kept, and a file you left out or encrypted today stays that way.
- **Files in your repository.** They don't change either. To get an older one back, use **Earlier versions** in Files.
- **Your hardware and your secrets.** Last month's display layout and Wi-Fi password don't come back.
- **Your other computers.** Going back changes only the computer you are at. If you keep the older version and push it, the others can get it too.

### The tray

The tray answers four questions, and keeps them apart because each has a different answer:

- **What is new from my other computers?** Commits in your repository that this computer doesn't have yet. **Get changes** shows what they would change here, and puts them together with your own. If two computers changed the same setting or file, Doma asks which one to keep.
- **What isn't active yet?** Changes that still need a build, a sign-in or a restart. After an update, a part such as the unlock screen can be left over that only shows at the next start. It waits here with **Restart…**, and nothing else has to wait for it.
- **What isn't committed?** Edits to the profile, and to the files you included, since the last commit.
- **What isn't pushed?** Commits your repository doesn't have yet.

From here you review the diff, commit the changes you pick and push. **Show diff** shows the TOML itself. For plain words, there is [History](#history).

```text
┌──────────────┐
│ Your changes │
├──────────────┴─────────────────────────────────────┐
│ New from thinkpad                                  │
│   2 versions                     [ Get changes ]   │
│                                                    │
│ Not active yet                                     │
│   Blender                  Built.   [ Activate ]   │
│                                                    │
│ Not committed                                      │
│   [x] Blender installed on desktop                 │
│   [x] Super + B opens Blender                      │
│   [x] Wallpaper: harbor.jpg                        │
│   Message: Set up my animation studio              │
│                      [ Show diff ]   [ Commit ]    │
│                                                    │
│ Not pushed                                         │
│   Nothing                               [ Push ]   │
└────────────────────────────────────────────────────┘
```

### Share and About Doma

**Share** hands over your setup and the files you included, as a Git repository, a bundle or a bootable image. **About Doma → Sources** shows which Doma build and which profile are running, says whether there is a newer Doma, and lets you change either one. [Sharing](SHARING.md) and [Installer](INSTALLER.md) describe both in full.

A desktop you try runs in a window with a colored frame that says **Preview**, so nobody mistakes it for their own. While that window has the focus, the preview gets every key, `Super` included. The frame says how to get out.

### Unlocking the disk

If the disk is encrypted, Doma asks for its passphrase before anything else runs. It is night, and the three houses of the logo are dark. The right passphrase turns on their lights, window by window, and day breaks while Doma starts. It ends on the ground of the desktop, where the greeter appears.

The screen always has Doma's own wallpaper, because yours is still on the locked disk. There is no mouse yet, so there are no buttons, and `Return` is enough. The bottom names the keyboard layout, because the wrong one is a common reason for a passphrase that doesn't fit. `Esc` shows the messages of the system instead.

### Greeter, lock screen and welcome

The greeter and the lock screen look like the desktop they lead to. There is only one, so the greeter has no menu to pick a session. The lock screen covers the session until you sign in again, even if the lock screen itself crashes.

If the computer has no profile yet, one welcome window offers two choices when you first sign in: **Start fresh**, or **Open a profile** from your repository, a file or a link.

## Before anything risky

| Action | Doma shows first | If you do nothing |
| --- | --- | --- |
| Move a display | The new layout, with a countdown | The previous layout returns |
| Install or remove an app | What will change, once it is built | It waits in the tray |
| Try someone's desktop | How it differs from yours, and a reminder that trying it means trusting its author | Nothing starts |
| Go to another version | What would change, and whether it needs a restart | You stay where you are |
| Get changes from another computer | What would change on this one | Nothing changes |
| Let a new computer read your secrets | Its name, and a short code to compare on both screens | It can't read them |
| Use a profile on this machine | A separate review, then a request to confirm it | Nothing changes |
| Share | Everything that goes along, with a warning about large files and files that usually hold keys | Nothing leaves your computer |
| Write to a USB drive | The drive's model and capacity, then a separate confirmation to erase it | Nothing is written |
| Install Doma | The destination disk and the partition plan | No disk is touched |

## Words on screen

| Doma says | It means | Doma doesn't say |
| --- | --- | --- |
| Keep after reboot | Add a rule to the profile for this folder | Persist, bind mount |
| Temporary | Won't survive the next reboot | Ephemeral, impermanent |
| Include in repo | Put the file into your repository. Your other computers get it, and it goes along when you share | Track, stage |
| Encrypted | Only your own computers can read it, and it stays behind when you share | Vault, sealed |
| Not active yet | In the profile but not in the running system | Dirty, pending switch |
| Version | A commit and the system built from it | Revision, generation, derivation |
| Go to this version | Put that version in place. Nothing is deleted | Roll back, check out |
| Try | Use without keeping | Sandbox, dev shell |
| Only on this computer | Put the setting into this computer's own file | Host-specific, override |
| Get changes | Fetch what your other computers pushed, and put it together with what is here | Pull, merge, rebase |
| Commit, Push | What they mean in Git. They're in the slogan, so they stay | Sync, save to cloud |

## A name for every control

Every control has a stable ID, a role and a readable name. Tests and agents find it by these, and a screen reader can use the same information. IDs start with the app: `files.keep-after-reboot` is the menu item, and `files.persistence` is the status of the selected folder. [Testing](TESTING.md#virtual-screens) shows them in use.
