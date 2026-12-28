# Status

What works on 26 December 2026, what doesn't, and what only the owner can try. This page says only what somebody has seen running.

**Doma runs in virtual machines, from the installer to the desktop, and since 26 December it is installed on the ThinkPad.** The installer was started out of another Linux, without a USB drive. The desktop comes up with a screen that is bright enough, and the keys for the volume and the brightness work. 0.1.0 asks for the passphrase of the disk on a plain console. The [screen of its own](DESIGN.md#unlocking-the-disk) came after that release, and so far only virtual machines have shown it (`vm-unlock`, `vm-install`). The first release is [0.1.0](https://github.com/darkcodi/doma-os/releases/tag/v0.1.0).

**The look is new since 26 December 2026.** Every window was drawn again after [the approved design](../design/README.md), and the desktop handles in a new way. What the apps do is the same. The results on this page are from before that, unless they say otherwise, and the release 0.1.0 has the earlier look.

## What is new, and what has to be checked again

New are the taskbar with its Start menu and its tray, Explorer in one window with an address, a side pane and a tree, windows that each stand alone, property sheets, balloons, small pixel letters, all icons, and the screens for unlocking the disk, signing in and locking. The picture in the [README](../README.md) is from a virtual screen with these programs: Explorer, **Your changes** with three changes, and the taskbar.

Profiles from before go on working. Old names in shortcuts, such as `open = "files"`, [mean the new apps](PROFILES.md#shortcuts).

| Check again | Why |
| --- | --- |
| Everything in `nix run .#check`, and the 115 cases on virtual screens | Their last complete run was before the new look |
| Tests 2, 3, 4, 7, 14, 21, 22 and 23 [below](#the-acceptance-tests) | They click in windows that are new, or replace the desktop while it runs |
| Tests 24, 25 and 26, and the memory | Every window is drawn in another way, so the numbers can be different |
| The ThinkPad: letters, icons and edges at its scale, the unlock screen, the keys with a picture | Letters are made of whole pixels only at a whole-numbered scale, and a virtual screen shows no real display |
| System Properties and Device Manager on a real computer | Both windows were only opened on virtual screens, Device Manager with a made-up ThinkPad. Without its window, the list was read on one real PC, and came out right as far as one can tell. Nobody has seen what a real laptop says about its fingerprint reader, batteries and ports, whether a device that is plugged in shows by itself, or `Super+Pause` on a real keyboard |
| My Computer on a real computer | Its numbers were compared on a PC with an encrypted Btrfs with several folders mounted from it, like that of Doma. It shows there as one disk, with the numbers of `df`. Nobody has compared them on a Doma computer, opened a drive from this window or looked at Doma that runs from a USB drive. Other disks that are built in were only tried with a made-up UDisks. Open is above all whether Doma can open the partition of a Windows that was put to sleep instead of shut down |
| Task Manager on a real computer, and an app that is really stuck | The windows were only opened on virtual screens. A small virtual machine with the real systemd lowered a made-up app that ran in circles, and gave it its priority back. Nobody has seen the balloon on a screen, how it goes with a real browser, whether something is taken for stuck that isn't, and what is said when the memory really runs short |
| Event Viewer on a real computer | The window was seen on virtual screens with a made-up journal. Nobody has looked at what months of a real laptop look like in it, or tried how long a search takes there |
| Services on a real computer | The window was used with a made-up systemd. Nobody has stopped a service of a real Doma computer with it, or turned one off for good. Some services of real computers may show up as added by you although NixOS brought them: then they are missing in `crates/units/services.toml` |
| Printers with a real printer | Nobody has printed with it. The windows and the sign were used with a made-up print service, and what Doma asks was tried with the real CUPS and its virtual printer on another system. Open are a real printer in the network and on USB, what one says when it has no paper or is switched off, and the test of a whole system, `vm-printing`, which has only been compiled |
| The print window with a real printer | Nobody has printed from it on paper. The pages went to a made-up print service, and the PDFs were read with Poppler and Ghostscript. Open are how Doma's font looks in print, whether margins, both sides and paper that lies come out as the window shows them, and a picture with colors |
| A printer that needs a driver | Nobody has tried one. The way from **Install** to the test page was used on a virtual screen with a made-up print service. Whether a page comes out right on a real Brother, Samsung or Epson, what those say about themselves over USB and in the network, and how long **Install** takes on a real computer is open. The test of a whole system with the real CUPS and brlaser, `vm-drivers`, has never run |
| Paint on a real computer | It was only used on virtual screens, with made-up movements of the pointer. Nobody has drawn with a real mouse or touchpad, pressed a real `Print`, or pasted a picture from it into Firefox |
| Try Doma on a real Ubuntu, Fedora or Arch | The wizard was used in tests and with a made-up computer, also by keyboard in GNOME 51 without a display, at 150%. There, its own frame shows and `Return` on the last page does nothing. Its title moved the window in Doma's compositor only. Nobody has seen it on KDE or on a real display of another Linux, installed the `.deb`, opened the AppImage by a double-click, or typed the password in the window of pkexec. Signing out of GNOME and KDE, the wait until the last program has closed, and what somebody sees until Doma starts are untried, too. So is a download of 1.9 GB from GitHub with it. The switch itself is the one of the script, with the image before the first stage in the archive instead of behind it |
| An update from 0.1.0 to this version while windows are open | The compositor and the bar have other names for some parts |

## What works

- **The README's example.** Install an app, give it a shortcut, change the wallpaper, activate, commit and push. A second computer builds the same desktop from the commit. The app was a terminal, because Blender needs 4.8 GB.
- **A clean start at every boot,** with kept folders that survive restarts and power cuts.
- **Telling an official release from a fork.** The programs of 0.1.0 asked GitHub about it and called it official. They didn't fall for a profile with the same number and another commit.
- **Choosing where Doma comes from** in System Properties: official releases, the main branch, a fork or a folder. On 26 December the ThinkPad went from 0.1.0 to the main branch that way, with finished programs from GitHub.
- **History,** there and back while the desktop runs. A version that doesn't start gives way to the one before.
- **Opening, trying, saving, using and sharing a profile,** as a file, folder, bundle, Git repository or link. **Try** boots a real second system.
- **Two computers with one profile,** encrypted files, letting in a third computer, and the recovery key.
- **Installing** from an offline and from a lightweight image, with an encrypted disk, and a complete move to a new computer.
- **Terminal,** Doma's own. It shows `vim`, `less`, `htop`, `git`, `tmux` and `cargo` as another terminal does, and stays open with a half-written line while the desktop is replaced. SSH was only tried within one computer, and an input method and a real laptop not at all.
- **Third-party apps:** Firefox, GTK 4 apps and X11 apps, with file dialogs, notifications and sharing one window.

To see it, run `nix run .#vm`, or [a session without a monitor](../AGENTS.md#see-it-run).

## The checks

`nix run .#check` runs them all: format, clippy, more than 4,000 tests, the NixOS modules and the tests in virtual machines. On a computer without Nix, it is `tests/nix.sh run .#check`. The 120 cases on virtual screens are extra, with `doma test`.

On 25 December, commit 94da51f passed all of it, in 87 minutes on the owner's PC. A fresh clone of e4e4efa had passed before. Of the cases, 110 passed on that day's build, and `lock.keyboard-layout` failed once and then passed 22 times. Most likely, a shortcut that is pressed in the moment when the keyboard layout loads gets lost.

Two more tests failed now and then during the night, and nobody has found out why: `x11_apps_stay_open_when_the_desktop_is_replaced` and `firefox_opens_a_page_and_takes_text` in the compositor.

## The acceptance tests

**Passes** means that everything in the [test](TESTING.md#acceptance-tests) was seen working, in a VM or on a virtual screen. The last column names the check that repeats it. Where there is none, somebody did it once by hand.

| Test | Result | What was seen, and what wasn't | Repeated by |
| --- | --- | --- | --- |
| 1. Two agents, one owner | In part | Two tasks saw only their own screens, and taking over stopped the agent at once. A virtual screen played the owner. Nobody checked the pointer and clipboard of a person at work | |
| 2. Kept and temporary | Passes | | `vm-kept` |
| 3. Rebuild from Git | Passes | With a terminal in place of Blender | `vm-story` |
| 4. One shared window | Passes | With a small app for calls, made for the test. It also ends when the window closes or the screen locks. Firefox passed it on 25 December, and nothing repeats that any more, because it takes a page with JavaScript | `vm-third-party` |
| 5. One profile, three sources | Passes | The link led to a local server | |
| 6. Someone else's failure | Passes | | |
| 7. A branch that moved | Passes | On a virtual screen, where a stand-in switches the system | |
| 8. Install offline | Passes | | `vm-install` |
| 9. Install lightweight | Passes | Not repeated since the last fixes to the installer | |
| 10. Late results | Passes | The older build was cancelled. That one finishes last happened only in a test of `crates/dev` | |
| 11. Edit after passing | Passes | | |
| 12. Fine alone, broken together | Passes | | |
| 13. Only a color | In part | The color showed after 2.5 seconds, without compiling. For the schema, only the list of tests to run was checked | |
| 14. Bad update | Passes | | `vm-bad-update`, `vm-updates` |
| 15. Back past a kept folder | Passes | | `vm-bad-update` |
| 16. Power cut | Passes | | `vm-power-cut`, `vm-root-reset` |
| 17. A display you can't see | In part | A layout that nobody confirmed went back. A layout that leaves no display visible wasn't tried | `vm-replace` |
| 18. Nothing personal in a share | In part | Passes for a repository, folder, bundle and single file. Nobody searched an image for all of the planted files | |
| 19. Hostile profile | Passes | On a virtual screen | `doma test --case about` |
| 20. Secrets on a new computer | In part | With the key, secrets open. Without it, Doma works and they stay locked. Nobody looked at how it asks for a sign-in | |
| 21. Locked stays locked | Passes | | `vm-replace` |
| 22. There and back | Passes | | `vm-going-back` |
| 23. A new desktop under open windows | Passes | From the release 0.2.1, with the programs that people have, to the present source, back in History and forward again: Explorer, Notepad, Terminal with a running program, Paint, Foot and an X11 app stayed, one of them minimized, one maximized and one half over the edge. **What was in Paint and in no file is lost when somebody leaves 0.2.1,** and only then: that release keeps no draft of it. While locked, only between two copies of the same programs | `vm-real-update`, `vm-replace` |
| 24. Nothing at rest | Passes | No frame and no wakeup in a minute with four windows, at 1440 × 900 and 5120 × 2160. The clock's change of minute wasn't seen | `doma test --case session.at-rest` |
| 25. Smooth while building | In part | Software, beside a build with Cargo and not an app that Nix installs. The compositor stayed within the budget in every frame: at most 3.9 ms of 4.1. In the slowest 1% of the frames, it and the app together took about 4.6 ms | |
| 26. No creep | In part | A thousand rounds for each of ten windows. Memory, threads and files of the apps ended where they began. The compositor grew by about 4 MiB in 5,000 rounds, probably from fragmented memory. Welcome, the greeter, the lock screen and the prompt weren't part of it | |
| 27. A preview sees only what you included | Passes | No recovery key was set up, so an encrypted file was only a rule | |
| 28. Everything comes along | In part | Files, SSH key and Wi-Fi password arrived. The signed-in app was a plain file, and no radio used the password | |
| 29. One profile, two computers | Passes | | `vm-two-computers` |
| 30. Files that follow you | Passes | | `vm-two-computers` |

## The milestones

| [Milestone](ROADMAP.md#the-milestones) | State |
| --- | --- |
| M0: Design and foundations | Done |
| M1: One window | Done |
| M2: One regression | Works. Test 13 is open in part |
| M3: Two agents | Works. Test 1 needs a person at a real desktop |
| M4: First boot | Done, in a VM |
| M5: Clicks become a commit | Works in a VM. Tests 13, 25 and 26 are open in part |
| M6: A desktop from a link | Works. Test 18 is done for everything but images |
| M7: Real hardware | Only what a VM can show, and one installation on the ThinkPad, where closing the lid puts it to sleep, opening it leads to the lock screen, and Wi-Fi works before and after. No dock, Bluetooth or battery was tried. Docking works on a virtual screen (`session.docking`) and with the made-up lid of a small virtual machine |
| M8: New laptop, same desktop | Works in a VM. Tests 18, 20 and 28 are open in part |
| M9: One click to Doma | The first release is out, and the switch from another Linux works, with a script (`vm-from-linux`). The app for it is [written](INSTALLER.md#try-doma-the-app), and nobody has started Doma with it on a real computer. The demo isn't started |
| M10: Loose ends | Not started. It gathers what is missing below |
| M11: Apps without a build | Not started. How long Nix needs today [was measured](FAST_CHANGES.md#what-is-slow) |
| M12: One system for everybody | Not started |
| M13: Apps that ask | Not started |

The first measurements, with a release build on a virtual screen of 5120 × 2160: all of Doma's programs together keep 11 MiB after sign-in and 24 MiB with four windows, and the compositor 4.5 MiB. The [budgets](PERFORMANCE.md#budgets) are 200 and 50.

## What is missing

- **The hashes of the finished programs.** The entry `programs-main` on GitHub has programs since 26 December 2026, and `programs-releases` isn't there yet. `nix/programs.json` is written with the next pack, and has the sizes of the downloads from then on. Until then, computers have nothing to compare a download with, and they compile a version of Doma that nobody has packed without a word.
- **A real Git host.** Pushing and getting changes used local servers without a sign-in. The search for updates has asked the real GitHub and NixOS once and found nothing newer, so installing an update was only tried with a made-up internet, although with the real programs of 0.2.1 (`vm-real-update`).
- **A whole home folder with a busy program in it.** What changed after the review goes along as it is by then. But if a program writes to a file in the seconds or minutes in which Doma packs all of them, Doma stops and names the file. Close that program and try again. Nobody has put a whole home folder on a real drive yet.
- **Final images.** The offline one, with Firefox and full compression, has 1.9 GB and is in the release. Nobody has installed it on a real computer yet.
- **Other people's apps come at their versions.** Doma can't check whether that version of nixpkgs comes from NixOS, and the review says so.
- **[An entry in the boot menu for each commit](FAST_CHANGES.md#a-commit-is-an-entry-in-the-boot-menu).** Today there is one for each system. A commit that only changes the wallpaper has none, and starting an earlier entry leaves the settings as they are.
- **Previews:** the clipboard, sound, USB and graphics card weren't tried, and no app can be installed in one.
- **Showing an agent one of your live windows.** An agent in its sandbox can't ask for one, so the time limit that [Security](SECURITY.md#showing-an-agent-one-live-window) promises isn't there either.
- **Reading the controls of third-party apps,** and screen readers for Doma's own.
- **[Power](PROFILES.md#power): the lid, the battery, charging and the power mode** were only tried with made-up services and a made-up display. No laptop has run its battery empty with it, stopped charging at 80%, lost a limit that another system had set, or slept with a closed lid after its other display went. That UPower gives a warning 20 seconds before it turns the computer off, and that it takes away such a limit, was read in its source and not tried. How much *Power saver* saves wasn't measured. If the key with the moon is set to ask, it does nothing while the screen is locked, because nobody could answer.
- **[The sounds of Doma](DESIGN.md#sounds)** were tried with the real PipeWire and made-up devices. The owner has listened to the files, but nobody has heard them on a real laptop when something happens: whether the first one comes right after signing in, whether the last one is heard to its end before the computer is off, and whether a USB stick or a memory card is noticed. Doma has no *Do not disturb* yet. The rule for it is there and waits for the switch. Several computers can have different sounds, but the tab Sounds doesn't offer it: `doma profile set --here` does.
- **[Mouse Properties](DESIGN.md#mouse-properties)** was tried on virtual screens with made-up devices, and in a small virtual machine with a mouse, a touchpad and a TrackPoint that the kernel takes for real ones. Nobody has felt any of it yet: whether the speeds reach far enough for the TrackPoint of a ThinkPad, whether the right button in the corner is where the thumb expects it, and whether 300 milliseconds are right until pointing at a file selects it. The sign-in screen doesn't know these settings. The larger pointers were only seen on virtual screens, in Doma's own windows. That Firefox and other GTK apps follow at once was tried with a stand-in for dconf, and nobody has seen it in a real one, in an app made with Qt or in an X11 app.
- **[Sounds and Multimedia](DESIGN.md#sounds-and-multimedia) and Volume Control** were tried with the real PipeWire and made-up devices, also both together, and on virtual screens. Nobody has heard the sound of **Test**, spoken into a real microphone, or used it with a Bluetooth headset: whether listening makes its music worse, and whether it is good again afterwards. Nobody has seen either what real loudspeakers, headphones and screens are called there. In Volume Control, an app that Doma has no icon for has the general one.
- **[What happens when nobody is there](PROFILES.md#when-nobody-is-there)** works on virtual screens and with the kernel's own drivers for virtual displays. The tab Screen saver of Display Properties changes when the picture comes and the password is needed, and [Power Options](DESIGN.md#power-options) changes when the displays go off and the computer sleeps. Nobody has tried it on a real laptop: how the pictures of the lock screen look on its panel and how long they take there, how long its panel takes to come back, whether a monitor on a cable stays quiet while it gets no signal, sleep on battery, and pulling the plug. Nobody has tried either whether it stays awake while somebody works on another console, and that it is locked after sleep was only tried in a small virtual machine. **If the session manager itself hangs,** a session that is locked stays covered, but nobody starts a lock screen: only another console helps then. Nobody has tried it with a real Firefox, Chromium, VLC or mpv, or with real music either, only with stand-ins that ask in the same way. VLC may ask for the displays with music, too. `vm-nobody-there` can't show a sleep, because the driver of its store refuses. It is about what happens then.
- **[The keyboard](DESIGN.md#the-keyboard)** was only tried on virtual screens: nobody has held a real key, looked at the light of real keys or at Num Lock on a real keyboard. A system with other [formats](PROFILES.md#the-keyboard-the-language-and-the-formats) wasn't built, and neither was an installation from an offline drive with another layout. What that has to build is on the drive now, but `vm-install` hasn't run since. Doma's own clock and lists don't follow the formats.
- **[Users and Passwords](DESIGN.md#users-and-passwords):** starting without a password. The window was only used on virtual screens. In a small virtual machine, the real `passwd` and PAM changed a password and stored it, also without a place to store it. Nobody has tried it on a real computer, and `vm-password`, with a power cut in the middle and the passwords of apps, hasn't run yet.
- **[Windows on several displays](DESIGN.md#windows-on-several-displays)** were only tried on virtual screens, one at 150% beside one at 100%: dragging windows and files between them, moving windows with the keys, and a display that goes in the middle of a drag. An X11 app and a dialog of GTK went there and back, too. Nobody has done any of it on real monitors: whether it stays smooth while a window is on both, and whether the pointer feels right at another scale.
- **[A photo of your own](DESIGN.md#users-and-passwords)** was tried with drawn photos on virtual screens and in tests, also turned ones, a panorama and HEIC. Nobody has chosen a real photo of a phone, seen it at the sign-in of a real computer, or gone back to v0.2.2 with one in the profile: there, the drawing from before should show.
- **[Stay awake](DESIGN.md#stay-awake)** was only tried on virtual screens and with made-up services. Nobody has given a talk with it, and the panel of a real laptop with a closed lid and another display wasn't tried either: no display of a virtual machine says that it is built in, so what the lid does to one is only a test of the rules. **Even with the lid closed was never tried on a real laptop:** that logind leaves a closed lid alone meanwhile, that the session locks when it closes, and that the computer goes to sleep in the bag when the time is over, is only tested with a made-up lid and a made-up logind.
- **[What several displays show](DESIGN.md#several-displays)** was tried on virtual screens and with the kernel's own drivers for virtual displays. Nobody has tried a projector, a television or a dock, and no real graphics card has drawn the same picture for two displays. The list behind `Super+P` was only opened on virtual screens. Nobody has held the keys of a real keyboard, pressed the key with a projector on it, or chosen anything with the lid closed. On some laptops that key sends `Super+P` and lets go at once. Then the list only flashes, and nothing changes.
- **Control Panel** can't change the hours of the night light.
- **[Windows on half of the screen](DESIGN.md#windows)** were only tried on virtual screens, at 100%, 125% and 150% and with a second display, with Doma's own apps, Firefox, two apps of GTK and an X11 app. Nobody has pushed a real mouse or a touchpad against the edge of a real monitor.
- **After Doma's desktop was replaced,** the middle-click selection comes back only once its app has the keyboard again.
- **Computers with ARM processors** were never built for. Images start only with UEFI.

## What only the owner can check

On the [PC and the ThinkPad](DECISIONS.md#the-first-computers). The installer erases the disk it is given, so back up first.

1. Write an image to a real USB drive, start from it and choose **Try Doma**. The disk isn't touched.
2. Graphics: both displays at their full size and rate, scaling, unplugging and plugging in, and OpenGL apps.
3. Docking and the battery. Sleep over hours.
4. Bluetooth, sound and removable drives.
5. Install, restart without the drive, and use it for a day. In a VM, the boot menu took about 25 seconds to appear, and nobody knows why.
6. Speed: frame times, input delay and power. A virtual screen can't show them.
7. Test 1: work on the desktop while two agents run.
8. Push to your own Git host, and get the changes on the other computer.
9. The [menu before the start](ARCHITECTURE.md#how-a-computer-starts) on real firmware. Only a virtual machine has shown it, with every kind of trouble (`vm-boot-menu`). Look whether the picture fills the panel, whether `Space` opens it, and whether **Linux Boot Manager** is still in the `F12` menu.

## What the owner has to decide

- After how long does an agent stop seeing a window that you share with it?
- Are these words right: "Doma couldn't check whether this is an official release"? Such builds come first in a review and aren't blocked.
- The approved design doesn't show every window and icon. The others follow its rules, such as the installer, the welcome window and icons for devices. Are they right?
- [What these docs filled in](DECISIONS.md#filled-in-by-these-docs) still needs a look.
