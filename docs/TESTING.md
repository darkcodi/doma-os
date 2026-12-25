# Testing

How Doma is tested: which test to pick, how to drive a virtual screen, what happens on a failure, and the acceptance tests that say when a [milestone](ROADMAP.md) is done.

The commands on this page don't exist yet. They are a [proposal](DECISIONS.md#filled-in-by-these-docs), and the [roadmap](ROADMAP.md#what-gets-built-after-what) says when each one is built.

## What gets tested

Doma OS is tested as one system: its own desktop on its own NixOS base, on virtual screens, in VMs and on the [first computers](DECISIONS.md#the-first-computers). Other desktops and other distributions are never part of a test run.

Third-party apps are tested from the outside. A few popular ones, such as Firefox and Blender, have to start and take input, and to use file dialogs and notifications if they have them. Apps made for one particular desktop aren't on the list. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

## Pick the cheapest test that can catch the defect

| Change | Shortest useful test |
| --- | --- |
| Colors, fonts, spacing | Reload them in a running app and compare the same window before and after. Pin fonts, locale, clock, seed and scale |
| Settings or a service | Test the state changes without a compositor. Simulate late replies, denied permission and lost devices. Run the same contract against the real service in a VM |
| App or shell | Reuse a warm session, [incrementally build](https://doc.rust-lang.org/cargo/reference/profiles.html) the affected package, restart it and replay the failing case |
| Compositor | Restart only the test session. Try focus, scaling, hotplug and input isolation |
| Speed and memory | Count frames, wakeups and memory on a virtual screen. Measure time and power [on real hardware](PERFORMANCE.md#how-it-is-measured) |
| System or security | Use [NixOS VM tests](https://nix.dev/tutorials/nixos/integration-testing-using-virtual-machines.html) for boot, login, lock, persistence, updates and rollback, with fresh [disk overlays](https://www.qemu.org/docs/master/system/images.html) over a pinned base. Boot and installation tests always start cold |

## Cases and fixtures

A **case** is a file with a starting point, a list of steps and what has to be true at the end, on screen and in the profile. The steps are the same actions that `doma screen` offers. A case is named after its place: `files.persistence` is in `tests/cases/files/`, and `--case files` runs everything in that folder.

A **fixture** is the starting point. `temporary-home`, for example, is a home folder with a folder named Sample in it, which contains Projects. Fixtures are in `tests/fixtures/`.

## Boot the exact change

`doma test` takes any [source](SHARING.md#two-choices), turns it into a [snapshot](PROFILES.md#snapshots) and runs a case against it. Local edits and new files you select are included without staging, committing or pushing them.

```sh
doma test ./profiles/amber/doma.toml --source . --watch --screen --case files
doma test ./profiles/amber --source . --vm --case reboot
doma test https://example.org/amber/doma.toml --vm --case desktop
```

- `--source .` takes the Doma build from this folder, including edits you haven't committed. Without it, the build named in the profile is used.
- `--screen` uses a warm virtual screen, for edits to your own interface code.
- `--vm` uses a clean VM, for anything about booting or persistence.
- `--host thinkpad` tests the setup of one of the [computers](PROFILES.md#several-computers) in the profile. Without it, only what they have in common counts.
- `--watch` takes a new snapshot after each change, reuses builds and reruns the affected cases.

Each run returns a run ID, a snapshot ID and a screen you can inspect. Two revisions can run side by side with identical fixtures. Doma then reports what differs in the picture, in the controls and in the profile.

## Virtual screens

A virtual screen is a complete Doma session without a monitor. Tests and agents find controls by name, act on them and check the result. This example keeps a folder named Sample and looks at its child, Projects:

```sh
doma screen create files-test --fixture temporary-home --size 1440x900
doma screen run files-test --wait-ready -- files
doma screen tree files-test
doma screen click files-test --role folder --name Sample --button right
doma screen click files-test --id files.keep-after-reboot
doma screen wait files-test --id files.persistence --value persistent --timeout 10s
doma screen open files-test --role folder --name Sample
doma screen click files-test --role folder --name Projects
doma screen wait files-test --id files.persistence --value inherited --timeout 10s
doma screen capture files-test --window files --out result.png
doma screen diff files-test --profile
doma screen destroy files-test
```

The name of an app means its active window, and `files.persistence` belongs to the folder selected there. Anything else would be ambiguous once a second folder is open.

The command is a client of a versioned local API and prints JSON. An optional MCP adapter offers the same API to agents as a tool.

- **Reading.** Every control has a stable ID, role, name, bounds, focus, state and list of actions. Third-party apps that offer none of this are handled by pixels and virtual input.
- **Acting.** A control can be used by name, or by real pointer and keyboard input that has to hit the right spot, including typing, scrolling and dragging.
- **Waiting.** Every wait is for a control or a frame and has a deadline. A target that is ambiguous or out of date is refused.
- **Checking.** An action returns the controls and the frame that changed. Pictures of a window, region or screen are made on request. A good test checks both what is on screen and what is in the profile.
- **Running several steps.** One request can hold a sequence of actions, waits and checks. It stops at the first failure, returns that step with its controls and a cropped picture, and leaves the session open.

[Olo's Agent Screens](https://olo-desktop.com/assets/manual) work like this today and are the model. How controls describe themselves is part of [building the toolkit](DECISIONS.md#what-the-toolkit-is-built-from). For third-party apps, [AT-SPI](https://gnome.pages.gitlab.gnome.org/gtk/atspi2/index.html) is [being evaluated](DECISIONS.md#to-evaluate).

## What a check runs

[`doma dev check`](DEVELOPMENT.md#from-a-failing-case-to-a-commit) picks tests by what changed, using [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html), [nextest filters](https://nexte.st/docs/filtersets/) and a map for everything Cargo can't see: assets, messages between programs, schemas and Nix modules.

1. The test that failed last time
2. Tests of everything that uses the changed code
3. More, if a lock file or a shared contract changed
4. The full suite, if something changed that isn't on the map

The full suite also runs regularly, to find gaps in the map.

## When a test fails

You get the first failure you can act on, as JSON: source location, expected and actual values, build ID and the command to replay it.

The rest goes into a **replay bundle**: the snapshot and source edits, architecture, case and fixture, plus the full logs, input events, controls and picture differences. Anyone with the bundle can run the same failure, even after your workspace has moved on.

```sh
doma replay ./amber-failure.doma
```

- Runs are private by default. Review code, logs and screenshots before you share a bundle, as a file or by URL.
- If a retry passes, the first failure stays on record.
- A changed reference picture always needs a person to approve it.

## Acceptance tests

Each test belongs to a [milestone](ROADMAP.md) and stays in the suite once it passes.

1. **Two agents, one owner.** Run two agents at once while the owner types. Each agent sees only its own session. The owner's focus, pointer and clipboard don't change. Taking over blocks new agent input immediately.
2. **Kept and temporary.** Keep one folder with files in it and leave a second one temporary. Reboot the test VM. The first folder is complete and the second is gone.
3. **Rebuild from Git.** Change the wallpaper, install an app and push from the tray. Boot a clean VM from that commit without copying the home folder. Both changes are there. Personal files need a backup and accounts may need a sign-in.
4. **One shared window.** Share one window, then revoke access. Other windows stay private, and both pictures and control updates stop.
5. **One profile, three sources.** Open the same multi-file profile from a folder, a bundle and a pinned URL. Apps, shortcuts and wallpaper match. Change the preview and choose **Save Profile As…**. The copy has the edits, and nothing was pushed or activated. Commit the copy to a new repository and boot it in a VM. The original and the host are unchanged.
6. **Someone else's failure.** Send a failing test to a second agent as a bundle, after the original workspace has changed. Include a new file Git doesn't track. The snapshot ID and the failure are the same, and the original Git index is unchanged.
7. **A branch that moved.** Advance a shared branch after previewing it. Activation uses the reviewed snapshot. A missing asset, or an import outside the profile root, stops the import before anything on the host changes.
8. **Install offline.** Boot the offline image in a clean VM with no network adapter and no shared Nix store. Try Doma and confirm the disk is untouched. Install, eject the image and reboot. The pinned app versions, services and wallpaper are right. `nix build .#checks.x86_64-linux.vm-install` does this with a small desktop, an encrypted disk and drives that are only files. Once the programs are compiled, it takes about ten minutes. It leaves about 5 GB of images in the Nix store, and is a part of `nix run .#check`
9. **Install lightweight.** Repeat with the lightweight image. Interrupt a download and confirm the destination disk is untouched. Resume, install and compare with the offline installation of the same snapshot.
10. **Late results.** Save two edits quickly and make the older build finish last. Its frame and results never replace the newer ones. Break compilation: the previous frame can't pass.
11. **Edit after passing.** Edit a selected file after a run has passed. `commit` runs the checks again for the new tree, leaves out an unrelated staged edit and preserves the owner's index.
12. **Fine alone, broken together.** Make two branches that pass on their own and fail together. The merge is blocked, with a failure of the combined tree that can be replayed.
13. **Only a color.** Change one color of Doma's look. A new frame appears without compiling Rust, rebuilding the system or booting a VM. Then change the shared profile schema, and the tests of every affected app run.

### Proposed additions

These cover promises that tests 1 to 13 leave unproven.

14. **Bad update.** Activate an update whose desktop doesn't start. After a few attempts the earlier version boots by itself. The profile still holds the newer revision, and Doma shows the two side by side.
15. **Back past a kept folder.** Keep a folder, then boot the version from before. The folder and its files are still there.
16. **Power cut.** Cut the power to the test VM at every step of **Keep after reboot**. Every file is complete afterwards, in the kept folder or in the previous root.
17. **A display you can't see.** Apply a layout that leaves no visible display and touch nothing. The previous layout returns.
18. **Nothing personal in a share.** Include a folder that is a Git repository itself. Plant an encrypted file, a signed-in session, a file that isn't included, a kept folder with a telling name and a file that was deleted but is still in Git history. Share in every form and search the results. Wherever files can go along, the included folder is complete, without its history. None of the others appears, not even encrypted or by name. Then add a `.env` file and a file of 11 MB to the folder and share to a Git host. Doma warns about both, and doesn't stop you.
19. **Hostile profile.** Open a profile that adds a package cache, allows remote sign-in and binds a shortcut to a shell command. Nothing runs. Choose **Use on This Machine**: the review lists all three first, and nothing is activated until you confirm.
20. **Secrets on a new computer.** Install on a clean VM from a profile repository, with the recovery key. Secrets decrypt, and the host key is new. Install again without the key: Doma still works and asks for a sign-in.
21. **Locked stays locked.** Stop the lock screen program while the session is locked. The session stays covered until someone signs in.
22. **There and back.** Commit a wallpaper, an app and a service as three versions, then change one more setting without committing it. In History, go to the first version and return, without a restart. The desktop matches the version at every stop. At the end the uncommitted change is back, and a folder kept in the last version was there the whole time.
23. **A new desktop under open windows.** Open Files, and a third-party app with unsaved text in it. Update Doma's desktop, then go back to the version before. Both windows stay open in their place, and the text is still there. Repeat with the screen locked: the session stays covered throughout.
24. **Nothing at rest.** Open a few windows and touch nothing for a minute. No frame is drawn except for the clock, no part of Doma wakes up by itself, and CPU and memory stay within their [budgets](PERFORMANCE.md#budgets).
25. **Smooth while building.** Install an app. While it builds, type, scroll and move windows. Every frame stays within its budget.
26. **No creep.** Open, use and close every app a thousand times. Memory, threads and open files end where they began.
27. **A preview sees only what you included.** Include a folder in Files, exclude one file in it with `doma exclude`, and include another file encrypted. Rename the excluded file in Files, and visit an older version in History. Then try a desktop and search the preview from the inside for the excluded file, the encrypted one, a file without an entry, an SSH key, a Wi-Fi password and a project of yours that you once built with Nix. None of them is there, and the included files are. Change one of those and close the preview. The original is as it was.
28. **Everything comes along.** Start with a computer that has photos, an SSH key, a signed-in app, a stored Wi-Fi password and an included folder. Build an image and add all other files in the review. Without the passphrase, none of the added files can be read from it, and none has been left in the Nix store. Install a clean VM from it with the recovery key. Everything is there, and all entries are what they were.
29. **One profile, two computers.** Run two VMs, `desktop` and `thinkpad`, on one repository. On the desktop, install one app for this computer only and one for both, and add a shortcut. On the thinkpad, set another wallpaper only there. Push and get changes on both. Each app is where it should be, the shortcut is on both, and each has its own wallpaper. Change one setting differently on both: Doma asks which one to keep. Stop keeping a folder on the desktop: the thinkpad still has it, with its files. Share from the thinkpad: the export has that computer's setup, and no computer names.
30. **Files that follow you.** Run two VMs, `desktop` and `thinkpad`, on one repository. On the desktop, include a text file and an encrypted credentials file for both computers, and a folder only for the desktop. Commit, push and get changes on the thinkpad. The two files are there and the folder isn't. The repository holds the text as it is, and nobody can read the credentials in it. Change the text on both: Doma asks which one to keep. Add a third VM. It can't read the credentials until one of the others allows it.
