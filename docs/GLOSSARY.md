# Glossary

## Four words that get mixed up

| Word | What it is | When you get a new one |
| --- | --- | --- |
| **Profile** | The TOML and assets that describe a desktop | You don't. It changes as you change settings |
| **Revision** | A Git commit, of a profile or of Doma itself | When you commit |
| **Snapshot** | A frozen copy of everything that decides the result, with an ID | When Doma tests, activates or installs |
| **Generation** | A built system the computer can boot. It records the snapshot it came from | When you activate a change that needs a build |

On screen, Doma calls a commit a **version**, together with the system and the apps that belong to it. Versions are what [History](DESIGN.md#history) lists.

## All the others

**Activation.** Making a change take effect: immediately, by live reload, after a rebuild or after a restart.

**App layer.** [The place for your apps](ARCHITECTURE.md#the-app-layer) beside the system, so that installing one needs no build.

**App proxy.** Keeps third-party apps connected while the compositor is replaced.

**App set,** or set of apps. All apps that are there at one moment, as one folder of links in the app layer. It never changes, and another app means another set.

**Arrival.** The step of a start in which Doma goes to the version that was chosen [before the start](ARCHITECTURE.md#from-the-menu-before-the-start), and moves the link to its apps. The unit is `doma-arrival.service`.

**Asset.** A file a profile needs besides its TOML, such as a wallpaper.

**Balloon.** How a notification looks: a small pale yellow box that points to the tray.

**Base system.** The system without your apps and settings, the same for everybody and built once for each release. [Planned](FAST_CHANGES.md#3-settings-are-read-at-the-start).

**Baseline.** The result of a case before you change anything.

**Budget.** The most that something may cost in time, CPU or memory. Checked like a test.

**Build.** What Nix does with a profile: it puts together a complete system that the computer can boot. A **Doma build** is something else, a version of Doma itself.

**Build ID.** Identifies the programs built from one snapshot for one target.

**Build Monitor.** The window that shows what each local or remote Rust build and test run did and how long it took. Its program is `doma-builds`.

**Build server.** A Doma computer that [builds Rust projects](DEVELOPMENT.md#building-rust-on-another-computer) for itself or another computer. It can also build Doma programs for an update from a folder. The computer receiving the update puts the system together and activates it.

**Bundle.** A folder in a single file. A **replay bundle** holds a failed test run, and the image has the profile it installs in one.

**Case.** A named test scenario: a fixture, steps and what has to be true at the end. Chosen with `--case`.

**Compositor.** The program that draws all windows and passes input to them. On Wayland it is also the window manager.

**Control Panel.** Where everything is set. Its package, its program, its names on the bus and every address such as `doma:settings/wifi` are called `settings`, because profiles, pins and running sessions use them.

**Desktop environment.** Everything between the system and your apps: compositor, taskbar, greeter, lock screen, settings and core apps. Doma OS has one, its own.

**Device Manager.** The tree of everything that is built into the computer or plugged into it, with drivers and problems. Its program is `doma-devices`.

**Doma build.** A version of Doma itself: a release or a branch, from the official repository or a fork, or a local source folder.

**Doma Explorer.** Doma's app for files and folders. In a sentence, Explorer is enough. Its command, its name in a profile and on the bus are `explorer`.

**Doma Update.** The [window](DESIGN.md#doma-update) for choosing where Doma comes from, looking for updates and installing them. Its program is `doma-updates` and its name in a profile is `updates`.

**Draft.** A text in Notepad that isn't saved yet, kept in Doma's own state. It is there again after a crash or a restart.

**Doma Keys.** Keeps [everything secret](DOMA_KEYS.md): logins, passkeys, SSH keys, tokens, values of projects and notes. Its window is the program `doma-keys`, and only its service `doma-keys-service` ever opens an entry.

**Earlier value.** What a field of an entry in Doma Keys had before. The last ten stay.

**Entry.** One thing in Doma Keys, such as a login or an SSH key, with its fields. Doma says "item" on screen where it counts them.

**Entry point.** The TOML file Doma reads first. `doma.toml`, unless you name another.

**Event Viewer.** What the system, Doma and apps have written, line by line, from the journal of systemd. Its program is `doma-events`.

**Exception.** A version of a package that may be [younger than 7 days](SECURITY.md#no-package-younger-than-7-days). It is a line in the profile, with the reason.

**Fixture.** The prepared state a test starts from, such as a temporary home with a folder named Sample.

**Flathub.** Where many makers publish their apps for Linux. Software [finds those](APP_ISOLATION.md#from-flathub) that nixpkgs doesn't have. The program that gets them is `flatpak`.

**Frame.** The edge and the title bar around every window. The compositor draws it, also for third-party apps.

**Guard.** The service that decides as root [what a program may do](SECURITY.md#becoming-root) with your consent, such as becoming root. It shows the window for that, and keeps the list **As root**.

**Hardware settings.** The disks, displays and drivers of one computer. Another computer has its own.

**Host.** The computer whose [setup](PROFILES.md#one-setup-for-one-computer) is in a folder such as `hosts/thinkpad/`. Each computer has one of its own.

**Included file.** A file from your home folder that is in your repository, encrypted or not.

**Inherited.** Said of a folder that is kept because a folder above it is.

**Isolated.** Said of an app that has a home folder of its own and [has to ask](APP_ISOLATION.md) for yours. It runs in a room.

**Kept, or persistent.** Survives a restart. Doma says "kept" on screen, and tests check for `persistent`.

**Keys in your files.** The list of [keys that lie around](SECURITY.md#keys-that-lie-around) in plain files, and the window that shows it. Its program is `doma-loose-keys`.

**Known hole.** A mistake in a published package that somebody can use against you, and that is on a public list. [Known holes](SECURITY.md#known-holes-in-packages) says how Doma finds them.

**Link to your apps.** It says which app set counts.

**Lock file.** `flake.lock`, which records the exact version of every input. In a project, the file that does the same for its packages, such as `Cargo.lock`.

**Mail.** Doma's app for reading and answering Gmail. Its program is `doma-mail`.

**Maker.** The file in a system that makes the app sets for it.

**Mock.** A picture of a design that clicks. It contains none of Doma's code. The approved design is in `design/`, as pictures of Doma itself.

**New project.** A project of somebody else that Doma sees for the first time. If it [starts programs by itself](SECURITY.md#projects-of-somebody-else), a window asks. Its program is `doma-project`.

**Note.** What the profile service writes down about a version: its number, and the system and the app set that it had here. The menu before the start has a line for each.

**Notepad.** Doma's app for plain text. Its program is `doma-notepad`, and profiles, shortcuts and cases call it `notepad`.

**Permission for a while.** What you allow a program with **For 4 hours** or **Everything it starts, for 4 hours**. [**Always**](DOMA_KEYS.md#always) has no end. **Allowed now** in Doma Keys lists those for its entries, and takes them back.

**Permission service.** Keeps [what each app may do](APP_ISOLATION.md) and has you asked. Its program is `doma-permission-service`, and the windows with the questions are `doma-ask`.

**Print window.** The window that Notepad, Paint and Picture Viewer open with **Print…**. Its program is `doma-print`.

**Printers.** The folder with the printers and what waits for them. Its program is `doma-printers`. The print service behind it is CUPS.

**Profile repository.** The Git repository that holds your profile. It is meant for you alone.

**Protected files.** What [only the programs on a short list](PROTECTED_FILES.md) may open: your SSH keys, the passwords of apps, and folders and files that you choose. Linux itself refuses all others.
**Put away.** Taken out of its place at the start of the computer, because it would [start by itself](SECURITY.md#nothing-starts-by-itself) and nobody has declared it. It is in `~/.local/state/doma/put-away`, and comes back with **Allow**. The program is `doma-starts`.

**Question at the first touch.** An app that opens a file or folder of yours by itself [has to wait](APP_ISOLATION.md#an-app-wants-a-file) until you have answered.

**Recovery key.** Opens your secrets after a new installation. You store it away from your computer.

**Resolver.** The code that turns a source into a snapshot.

**Room.** The sandbox that one isolated app runs in: what it sees of the computer is all there is for it. [Its program](APP_ISOLATION_DESIGN.md#the-room) is `doma-room`.

**Run ID.** Identifies one test run.

**Secret.** An encrypted file or password in your repository. Nobody else can read it.

**Security Settings.** The window in Control Panel with a box for each piece of Doma that [protects](DESIGN.md#security-settings), such as the question before a program becomes root.

**Services.** What runs in the background, with a plain name for each. systemd runs them. Its program is `doma-services`.

**Setup.** What a profile says about the desktop: apps, services, shortcuts and settings. Your files and secrets are the rest of it.

**Source.** Where a profile or a Doma build comes from: a folder or a repository.

**Start menu.** The menu behind the Start button. `Super` opens it, too. The code also calls it the Start menu.

**System Properties.** What this computer is, and which Doma and which profile run on it. It was called About Doma, so its program, its name on the bus and in shortcuts, and its cases are called `about`. Its addresses begin with `doma:system`.

**Task Manager.** The window with everything that runs and what it uses. It ends programs. Its program is `doma-tasks`.

**Taskbar.** The bar at the bottom of the screen: the Start button, a button for every open window, and the tray.

**Temporary.** Gone after the next restart.

**Toolkit.** The code that draws windows, text and controls for every part of Doma's desktop.

**Tray.** The right end of the taskbar, with small signs and the time.

**Try Doma.** The first choice when the USB drive starts: a [desktop to try](INSTALLER.md#starting-from-the-drive), which leaves the disks of the computer alone.

**Usual Linux.** The libraries that [apps from files](APP_ISOLATION.md#from-a-file) expect around them, as Ubuntu or Fedora have them.

**Vault.** A part of an account at 1Password, such as *Personal*. One that others can change, too, is a [shared one](DOMA_KEYS.md#the-same-as-1password), and Doma names it wherever something from it could be mistaken for yours. What Doma Keys has itself is never called so on screen.

**VM.** On screen, the small virtual machine that a downloaded app can be [opened in](APP_ISOLATION.md#in-a-vm). Its program is `doma-vm`.

**Virtual screen.** A complete Doma session without a monitor, for tests and agents.

**Visit.** Looking at another version from History. Nothing is deleted, and you can return.

**Watcher.** The part of Doma that notices apps that are stuck, and lets those that you see go before the others. Its program is `doma-watcher`.

**Your changes.** The window behind the first sign in the tray. It shows what is new, not active, not committed and not pushed. Its program is `doma-changes`.
