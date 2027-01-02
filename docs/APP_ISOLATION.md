# App isolation

On a phone, an app can't read your photos until you allow it. On most computers, every app that you start can read everything that you can. In Doma, an app from outside Doma runs in a room of its own, and has to ask for what is yours.

**It was built in the night of 29 December 2026,** for version 0.3.0. [Status](STATUS.md#apps-that-ask) says what was seen working and what nobody has tried. The owner decided [what an app may do](#what-the-owner-decided) and chose [the main windows](#the-windows) on 28 December. Other windows were [built after the closest picture](#windows-without-an-approved-picture), and the owner has approved some of them since.

This page says what you see and what you can rely on. [How it works inside](APP_ISOLATION_DESIGN.md) is for whoever changes it, and [every option that was shown](APP_ISOLATION_OPTIONS.md) is kept, too.

## How it feels

1. You install an app and open it. It has a home folder of its own, and nothing of yours is in it.
2. At this first start, one window asks what it may do. It is filled in with careful answers, so **Start** is enough.
3. You open a file with **File › Open**. The dialog is Doma's, so the app gets the file that you chose, and nobody asks anything. The same goes for a file that you open with the app in Explorer.
4. The app opens a picture by itself. It has to wait, and Doma asks: may it?
5. Doma remembers the answer. You can change it later, in the app's properties or in Control Panel.

**You have the last word,** as [everywhere in Doma](SECURITY.md#rules). One click sets every listed answer to **Yes**. Nothing asks for a password.

## Which apps are isolated

| App | Isolated |
| --- | --- |
| An app from nixpkgs that you install from now on | Yes |
| [An app from Flathub, a Debian package or a downloaded file](#where-apps-come-from) | Yes, from the first day |
| [An app from before](#apps-from-before) | No, until you want it |
| An app given **Allow everything**, or **Yes** in every row of its first window | Yes. Its own home, individual exceptions and restrictions for all apps stay in place |
| [An app that is a part of the system](ARCHITECTURE.md#apps-that-need-a-part-of-the-system), such as Steam and 1Password | No, because it needs that part |
| Doma's own apps | No. They are a part of Doma, and some [give up what they never need](SECURITY.md#domas-own-apps) |
| Terminal, and everything that you start in it | No. What you type there runs as you. An app from nixpkgs that opens in Terminal, such as `htop`, is a part of that |
| A program of your own that you have put into the Start menu | No, if it isn't from the Nix store |

What isn't isolated can read and change all of your files, also those with the answers. So isolation protects you from the apps in rooms, and not from a harmful program that you start in Terminal.

### Apps from before

**An app that was installed before isolation came stays as it is.** The same goes for an app that already used your home on this computer because you gave it **Allow everything** in an older Doma. Your bookmarks and sign-ins stay where they were. Bringing answers from another computer cannot put an app outside its room.

**To isolate such an app,** open its properties and choose **Don't allow everything**. The next time it opens, it uses its own home folder. If it has no previous answers, Doma asks what it may do. Its files and sign-ins in your home stay there. **Allow everything** won't switch it back or copy those files.

## What the owner decided

On 28 December 2026:

- **A new app may do nothing, but it can ask.** The window with all rights comes at the first start of the app, not at installation.
- **Ask means each one.** Each internet address, each file or folder and each program is a question of its own. You can give an app a single file, and only for reading.
- **Other programs count too,** and not only links that open in another app: `ffmpeg`, `bash` and `grep`, console programs included. What came together with the app may start from the beginning, because it can reach only what the app can. All of it is listed, and each helper can be changed to **Ask me** or **Don't allow**.
- **Recording the screen** is asked each time for some apps, such as Zoom, and allowed for good for others, such as OBS.
- **Every answer can be changed,** at two places: in the properties of the app, and on a page in Control Panel with the answers of all apps together, "so I don't have to look through apps to find out where I gave internet access or what can read this my secret folder". Addresses can be added by hand, also with a wildcard such as `*.blender.org`.
- **Open in VM** starts something suspicious in a [small virtual machine](#in-a-vm), which is gone afterwards and starts in less than a second.
- **An app that brings a file for the system** waits for the build, as the app layer does it already.
- **Software has only Install and Remove,** no Try.
- **A history of what apps did to files** is [planned](FILE_HISTORY.md), and not for the nearest releases.

On 29 December 2026, after it was built:

- **Apps from before stay as they are,** and every app that is installed from now on is isolated, also from nixpkgs.
- **The answers belong into the profile,** so that a new computer knows them and History shows each change.
- **The question about an address** asks how far a yes goes, **everything behind a question goes dark,** and **Allow** is the default for the camera and the microphone.

What the agent decided while it was built is marked as such in [Decisions](DECISIONS.md#app-isolation).

## The windows

The owner chose these on 28 December 2026, and Doma's windows are built after them. Most pictures here are still the mock windows that he saw, with made-up names and answers. [`app_permissions.rs`](../crates/toolkit/examples/app_permissions.rs) draws them, and all of them side by side are in [one picture](../design/app-permissions.png).

### The first start of an app

![The first start of Blender: a table with No, Ask and Yes](images/app-isolation/first-start.png)

It comes once for each app, when you open it for the first time. Nothing of the app runs before you have answered.

| Control | What it does | Chosen at the start |
| --- | --- | --- |
| **Internet** | The addresses of the internet | **Ask**. **Yes** for a browser from nixpkgs, and **No** for an app from Flathub that says it needs none |
| **Devices at home** | Router, printer, TV and other computers at home | **No** |
| **Your folders** | Your files and folders | **Ask** |
| **Other programs** | Programs that didn't come with the app | **Ask** |
| **Screen** | Screenshots and recording | **Ask** |
| **Camera** | | **No** |
| **Microphone** | | **No** |
| **No**, **Ask**, **Yes** | Never, a question for each one, or always | |
| **Start** | Saves the answers and starts the app. It is the default button | |
| **Cancel** | The app doesn't start, and the window comes again the next time | |

**Yes** in every row answers just those seven questions. The clipboard keeps its own answer. You can change it in Properties or Control Panel.

### An app wants a file

![GIMP wants to open sea.png in Pictures](images/app-isolation/ask-file.png)

It comes when an app with **Ask** opens a file or folder of yours by itself, without **File › Open**. The app waits until you answer.

| Control | What it does | At the start |
| --- | --- | --- |
| **It may also change it** | Adds changing to reading | Off. On if the app wants to change it |
| **Only until GIMP is closed** | The answer ends with the app | Off |
| **Only this file** | The app may read this file. It is the default button | |
| **All of Pictures** | The app may read the whole folder | |
| **Don't allow** | The app gets an error, and Doma remembers the no | |

The two boxes count for both yes buttons. An empty folder instead of yours, or files that you choose, are given in the app's properties.

If the name alone doesn't say where the file is, the whole path stands below the question.

### The properties of an app

![The tab General of Firefox's properties](images/app-isolation/app-general.png)

Every app has properties, also Doma's own. Right-click it in the Start menu, its shortcut, its button in the taskbar or the title of its window, and choose **Properties**. The tabs are **General** and **Permissions**. As in every property sheet, a change counts with **OK** or **Apply**.

**General** says what the app is, where its program is, how large it is, its version, and when it was installed and last opened. The path is that of the file that really starts, behind all links, and it is selected, so `Ctrl+C` copies it. **Open in Explorer** opens its folder with this file selected. It is above **Properties** in the menus of the Start menu, of a shortcut and of a button in the taskbar, too.

**A path is never a guess.** A window can say that it belongs to any app, so Doma asks the kernel which program its process runs. If that is another one, the window shows that program and not the app's. If Doma doesn't know a path, it says why, and there is no **Open in Explorer**: the program has ended, for example, or it belongs to another user. Windows of X11 apps say nothing about their program, so there the entry in the Start menu counts.

![The tab Permissions of Blender's properties](images/app-isolation/app-permissions.png)

**Permissions** has a list for each right. Internet, folders and programs have a button beside it, for [single answers](#single-answers), and how many there are. Below are two buttons:

| Control | What it does |
| --- | --- |
| **Allow everything** | Sets all eight rows to **Yes**. You can still change each one. Individual answers, including **No**, **Read** and **Empty folder**, still count. Restrictions for all apps, [Protected files](PROTECTED_FILES.md) and [Doma Keys](DOMA_KEYS.md) still apply |
| **Forget all answers** | The next start asks as the first one did |

![The tab Permissions of Explorer's properties](images/app-isolation/app-of-doma.png)

**What can't be isolated** has the same tab, with eight grey answers that say **Yes** and the reason below them. These are Doma's own apps, those that are [a part of the system](ARCHITECTURE.md#apps-that-need-a-part-of-the-system) such as Steam, and programs that nobody has opened from the Start menu. Some of Doma's own apps [give something up](SECURITY.md#domas-own-apps) each time they open. Those rows say a grey **No**, and the sentence names them: **Internet** and **Devices at home** for Notepad, Paint, Picture Viewer, Calculator, Minesweeper and Solitaire, and **Other programs** for all of these but Picture Viewer, which opens pictures in other apps.

#### Single answers

**Addresses…**, **Folders…** and **Programs…** open a window with a list. It says at the top what happens with everything that isn't in it. What you change there counts with **OK** or **Apply** of the properties, too. **Close** loses nothing and applies nothing.

![The internet addresses of Blender](images/app-isolation/app-internet.png)

| Control | What it does |
| --- | --- |
| **Other addresses** | What happens with an address that isn't listed: **Ask me** at the start |
| The list | **Address**, **Answer** (**Yes** or **No**) and **Last used**. A `*` stands for any front part. `*.blender.org` counts for `blender.org`, too |
| **Add**, then **Allow** or **Don't allow** | Puts a typed address into the list |
| **Change…**, **Remove** | Changes or forgets the chosen line |

![The files and folders of Blender](images/app-isolation/app-folders.png)

| Control | What it does |
| --- | --- |
| **Other files and folders** | **Ask me** at the start |
| The list | **File or folder**, **May** (**Read**, **Read and change**, **Empty folder** or **No**) and **Last used**. **Empty folder** shows the app an empty one in place of yours |
| **Add file…**, **Add folder…** | Gives a right before the app asks |
| **Change…**, **Remove** | Changes or forgets the chosen line |

![The other programs of Kdenlive](images/app-isolation/app-programs.png)

| Control | What it does |
| --- | --- |
| **What came with it** | **Allow** at the start. **Ask me** makes each helper a question |
| **Everything else** | **Ask me** at the start |
| The list | **Program**, **From** (the app itself or **Your apps**), **Answer** and **Last started** |
| **Allow**, **Don't allow**, **Ask me** | The answer for the chosen program |

**Open with Firefox** allows the app to send Firefox a link or file. Starting a Firefox command is a separate answer, even if you chose **Don't ask again**.

A tab **History** belongs to the [later plan](FILE_HISTORY.md) and isn't built.

### App Permissions in Control Panel

![App Permissions with the internet addresses of all apps, as it was built](images/app-isolation/built-app-permissions-internet.png)

| Control | What it does |
| --- | --- |
| **What**, on the left | **Internet**, **Folders and files**, **Other programs**, **Devices at home**, **Screen**, **Camera**, **Microphone**, **Clipboard** |
| **Search** | Type an app, an address or the name of a folder or file. For a file, the list also shows who can reach it through the folder around it. If there is nothing, it says under which other kind there is |
| The list on the right | Every answer of every app for that kind. An app that may do everything is in each of them, as **Not isolated** |
| **Add…**, **Change…**, **Remove** | The same answers as in the app's properties |
| **No app may use the camera**, **No app may use the microphone** | Below the lists of these two. They count for every app in a room, whatever it was allowed |
| **Close** | |

As elsewhere in Control Panel, a change counts at once.

### The properties of a folder

![The tab Apps of the folder Secret, as it was built](images/app-isolation/built-folder-apps.png)

In Explorer, **Properties** of a folder has the tab **Apps**.

| Control | What it does | At the start |
| --- | --- | --- |
| The list | Every app with an answer for this folder, and those that aren't isolated: **App**, **May**, **Last used**. If an answer is about a folder around this one, the column **Through** names it | |
| **Add…**, **Change…**, **Remove** | Gives, changes or forgets a right | |
| **No app may ask for this folder** | For an app in a room, the folder isn't there at all | Off |

### Open in VM

![Open free-converter.AppImage in a VM?](images/app-isolation/open-in-vm.png)

`doma-ask open-in-vm` shows it for a downloaded app. Nothing in Doma opens it at the moment: a double-click leads to [the wizard](#from-a-file) instead. The program and the machine are still there.

| Control | What it does | At the start |
| --- | --- | --- |
| **With internet** | The machine gets the internet, but no device at home | Off |
| **Open in VM** | Runs it in the machine. It is the default button | |
| **Open without VM** | Runs it as an isolated app on your computer | |
| **Cancel** | Nothing runs | |

## Windows without an approved picture

**The agent built these on 29 December 2026 while the owner slept.** On the same day the owner chose those for an internet address, a device at home, the camera and the microphone. The others haven't been agreed to yet. Each follows the closest picture that the owner was shown. The pictures here are what Doma draws, with made-up names.

| Case | Built after | As it was built |
| --- | --- | --- |
| An app wants an internet address | [The question from before the answer for each address](images/app-isolation/internet-first-try.png). It now says how far a yes goes. An app that uses a number gets a sentence about that | ![Blender wants to use the internet](images/app-isolation/built-ask-internet.png) |
| An app wants a device at home | The same | ![Kdenlive wants to use a device at home](images/app-isolation/built-ask-device-at-home.png) |
| An app wants to look into a folder | [The question for a file](images/app-isolation/ask-file.png), without **Only this file** | ![GIMP wants to look into Pictures](images/app-isolation/built-ask-folder.png) |
| An app wants to look into all of Home | The same. There is no yes, because nobody should give that away in passing | ![GIMP wants to look into Home](images/app-isolation/built-ask-all-of-home.png) |
| An app starts a program from outside | [The question for a helper](images/app-isolation/ask-helper.png), with another sentence about where it is from | ![Kdenlive wants to start ffmpeg, one of your apps](images/app-isolation/built-ask-program-outside.png) |
| An app opens a link or a file in another app | [Telegram wants to open a page in Firefox](images/app-isolation/open-other-app.png), with the whole address. **Don't open** is the default button | ![Telegram wants to open a page in Firefox](images/app-isolation/built-ask-link.png) |
| An app wants to record the screen | [The choice of a window or screen](images/app-isolation/screen-choose.png), with a box that allows it for good | ![What may OBS Studio see?](images/app-isolation/built-share.png) |
| An app wants the camera | The question for a file, with **Allow** alone | ![OBS Studio wants to use the camera](images/app-isolation/built-ask-camera.png) |
| An app wants the microphone | The same | ![Audacity wants to use the microphone](images/app-isolation/built-ask-microphone.png) |
| An app reads the clipboard without a key for pasting | The same | ![KeePassXC wants to read the clipboard](images/app-isolation/built-ask-clipboard.png) |
| The tab **General** in the properties of an app | An [earlier picture](APP_ISOLATION_OPTIONS.md#6-where-do-you-see-and-change-it-all) | [Above](#the-properties-of-an-app) |
| The other kinds in **App Permissions**, the search field, and the boxes that turn the camera and the microphone off for all apps | [The page with folders](images/app-isolation/cp-by-kind.png), which the owner chose | ![App Permissions with the camera](images/app-isolation/built-app-permissions-camera.png) |
| An app fails because of an old no | [A balloon](images/app-isolation/blocked-balloon.png), proposed without an objection. It also says when you said no, and a click opens the app's properties | |

**Also new:** while a question is open, [everything behind it goes dark](DESIGN.md#a-question-about-an-app). After a change that a running app doesn't feel yet, a small window offers **Restart now** and **Later**.

**Not there:** a sign in the tray while an app uses the camera or the microphone. While the screen is recorded, [the line and the sign](DESIGN.md#sharing-a-window-or-display) are the same as for every app.

## Rules for the questions

- **Nobody can answer them for you.** Doma draws them above everything, and no app can cover them or click in them. The buttons wait 0.7 seconds, so that you don't hit one by accident. If you were just typing or clicking, they wait until you have stopped for 1.5 seconds. The window of **File › Open** waits in the same way.
- **A stranger says where it is from.** An app calls itself whatever its maker likes. So a downloaded one has *(downloaded)* behind its name in each question, and one from Flathub *(from Flathub)* if it is called like another app or like Doma. Letters that only look alike don't help it.
- **One question at a time,** and only from an app that you can see. The question of a hidden app waits until you look at its window.
- **A second no counts for more.** Say no to a second file in the same folder, and it is a no for the folder. It is the same with a second address of one site, a second address that is only a number, and a second device at home. Then nobody asks again.
- **After three noes in a row, an app has to wait** with its next question: a minute, then two, then four, and at most about an hour. A yes ends that, and so does a change in its properties. An app with many questions lets the others have their turn.
- **A question ends after 5 minutes.** The app gets a no that nobody remembers, so the next try is a question again. Closing the window with the × is the same. Whoever closes it twice has said no until the app is closed.
- **You hear about an old no.** If an app fails because of one, a balloon says so once for each run of the app.

## What an answer means

- **Allow without the tick at "It may also change it" is for reading only.** If the app wanted to change the file, that part is a no.
- **After a no, an app gets an error** when it opens a file or lists a folder, and never an empty folder. A backup program that sees an empty folder would delete the copies. If you want the app to go on with an empty one, choose **Empty folder** in its properties.
- **Without internet, an app finds no connection,** and no refusal. So it does what it does on a train.
- **A right that you take away is gone at once** for everything new. Connections and recordings end, too. What the app has open stays open until it is closed, such as a file, or a camera that it uses without the portal. So Doma offers to restart the app. After **No app may use the camera**, a balloon names each app that still has it.
- **What an app starts has the rights of that app.** If Kdenlive starts your `ffmpeg`, it sees what Kdenlive may see.
- **Cargo in a room uses your [build server](DEVELOPMENT.md#building-rust-on-another-computer),** such as when Claude builds a project. Whether the app may start `cargo` counts for that, too. The server gets the project and sends back the results. It [downloads packages](SECURITY.md#the-build-server) only for an app that may use every address, on the internet and at home.
- **A link opens in the other app with the rights of that one.** So that is a way out of the room, and the question says what the address can carry. Without **Don't ask again**, it is asked each time. For Terminal, scripts and other files that could start something, an answer counts only for that one link or file.
- **Files with a dot in front, such as `~/.ssh`, are never a question.** For the app they aren't there. Only a line that you add in its properties gives one away.
- **The answers are in your profile,** in a [file of their own](PROFILES.md#what-each-app-may-do), and so in your private repository. A new installation knows them, and [History](DESIGN.md#history) shows each change. Going back there leaves them as they are, so no app gets an old right again.
- **They count at once,** also if the profile can't be written right then.
- **Some things stay on this computer:** when something was used last, answers for one time or until the app is closed, and files that you chose in a dialog. So using an app never changes your profile.

## What an app can still learn without a yes

An app in a room sees none of your files, but it isn't blind:

| It can find out | Because |
| --- | --- |
| Your account name, and that your folders are called Desktop, Documents, Downloads and so on | Programs look for these places. Your other folders in Home don't show |
| Whether a file with an exact name is there, how large it is and when it was changed | Programs look at that before they open a file. The app has to guess the whole path. Nothing is said about names with a dot in front. Of a folder with **No app may ask for this folder**, it can find out only that something with that name is there |
| The names of the programs that you have installed | Each has a stand-in in the room, so that the app can ask for it |
| That somebody has copied something, and whether it is text or a picture, while its window is in front | Its menu has to know whether **Paste** can be used. It doesn't get what was copied |
| Your language, your time zone, and how Doma looks | It should look right and show the right time |
| The kernel, the processor, the memory and the graphics card | It needs them to run |

Without a question, an app can also play sounds, show balloons and put a sign into the tray.

It can't see the name of your computer, other programs that run, your Wi-Fi, the other apps' files and passwords, or what is typed into another window. The number that identifies a Linux computer is another one for each app, so two apps can't recognize the computer by it.

## In a VM

Isolated apps still share one Linux kernel with everything else, and a mistake in there can let them out. A virtual machine has a kernel of its own. **Open in VM** runs a downloaded app in a small one, and nothing of yours is in it. A double-click on the file [doesn't offer that any more](#from-a-file).

- **Its windows stand among yours,** with *(VM)* behind the title. No app in there can hide that.
- **It has no file of yours,** and nothing else of the computer: no device at home, no other program, no sound and no camera. It gets what you have copied only when you press the keys for pasting.
- **When you close the app, all of it is gone,** also what you have saved in there.
- **With internet** is a choice for this one time.
- **It asks nothing.** There is nothing to ask for.

**It isn't quite as fast as the owner wished.** The app itself starts after 0.6 seconds at best, but [its window takes longer](PERFORMANCE.md#what-the-vm-costs): 1.5 seconds for a small one, and 12 for a large one. The machine has no graphics card, so games are slow. It needs a processor with virtualization, and that has to be on in the firmware. Otherwise a balloon says so.

## What it can't do

- **It doesn't make an app honest.** What you let it read, it can send away if it also has the internet.
- **A mistake in Linux itself** can open the room. Only the VM helps against that.
- **Terminal and code editors need nearly everything** to be of any use.
- **It says nothing about programs without a room.** They run as you. They can change the answers themselves, and answer a question about an app or about a project that they have started.
- **An app that fills the screen can draw a picture of a question.** Nothing that you click in there allows anything. If you want to be sure, tap `Super`: with a real question, nothing happens.
- **A no can get lost on a full disk.** Then Doma asks again.
- **Some apps look for files by themselves.** A project in Blender or Kdenlive names its pictures and films, and the file dialog knows nothing of them. So there are questions.

These limits of a room remain even with **Allow everything**.

- **Gamepads, and programs for 32 bits.**
- **Finding devices at home by itself,** such as a Chromecast or a printer that isn't set up in Doma. An address like `printer.local` works after a yes.
- **Connections from outside,** for example when an app hosts a game or shares files.
- **Reaching this computer itself,** such as a web server that you run in Terminal.
- **A camera that the app opens without asking Doma.** Apps that do it the old way need **Camera** on **Yes** before they start.
- **Moving a file of yours to the trash,** probably. Nobody has tried it with a real app.
- **Noticing at once that another program has changed a file of yours.** The app sees the change when it opens the file again.
- **Keys that work everywhere,** such as push-to-talk while another window is in front. Doma has no way for that yet, for any app.

## Where apps come from

| Source | Used | Why |
| --- | --- | --- |
| nixpkgs | First, as today | Built and signed by one project, and pinned by `flake.lock` |
| [Flathub](https://flathub.org/) | Second | Many makers publish there themselves, and every app says what it needs |
| [Debian packages](#debian-packages) | Third | Apps from Debian and from their publishers' own repositories |
| A downloaded AppImage, `.deb` or `.rpm` | Open the file | Some apps are nowhere else. Doma unpacks them and never runs their install scripts |
| The [AUR](https://aur.archlinux.org/) | No | Build scripts by anybody, which nobody reviews. Nami [tried the 275 most used](https://namios.dev/docs/nami/aur), and 38 couldn't be built |
| Homebrew | No | Its apps with windows are for the Mac |

The owner chose the first sources on 27 December 2026 and added Debian packages on 31 December.

### From Flathub

![Software finds Clocks on Flathub](images/app-isolation/built-software.png)

**Software also finds apps from Flathub, and says so beside them.** It shows only those that nixpkgs doesn't have. The first search fetches Flathub's list, which takes about 120 MB on the disk. After that, a search fetches it once a day at most, and never over a connection that costs money.

- **Install** and **Remove** work as with every other app. The first one also gets the program `flatpak`.
- **The app and its exact version are in [your profile](PROFILES.md#an-example),** so another computer gets the same one. If Flathub doesn't have that version any more, Doma says so.
- **[Doma Update](DESIGN.md#doma-update) brings newer versions.** They are there without a restart, and an open app keeps the old one until you open it again. If you go back in [History](DESIGN.md#history), the app goes back, too. That takes a download.
- **It asks like every other app.** What Flathub allows it gives it nothing here. Only if it says that it needs no internet, it begins with **No** for that. Flatpak's own sandbox runs inside of the room, and the room is the wall.
- **It opens its own links,** such as `tg://` for Telegram, by the [same rules as an app from a file](#from-a-file).

### Debian packages

**Software searches Debian and can also find apps at their publishers.** It looks up publishers in [Debian's extrepo directory](https://packages.debian.org/trixie/extrepo). For example, a search for Claude Desktop can find Anthropic's own repository. The search words stay here. For extrepo, Doma contacts only publishers whose entries match the search. A search waits for a connection that costs nothing to fetch new lists.

- **[Software's settings](PROFILES.md#settings-in-domas-apps)** let you turn extrepo off and add repositories of your own. Turning it off leaves Debian and the repositories you added available. It leaves your installed apps alone.
- **Install** gets the app and the packages it needs. Doma checks the signatures on the lists and each file against its list, then unpacks everything into the app's room. The first such app also needs the usual Linux that Doma gets for downloaded files.
- **The app stays on this computer.** The profile remembers which sources you chose. When Software finds a newer version in the same repository, close the app and install that version in Software. It keeps the app's home and your answers. Another publisher's app with the same name gets neither.
- **Remove** takes away the app, its copy of the packages and what the app kept in its own home. Your own files stay.

Doma never runs the repository's commands or the packages' install scripts. Some apps depend on those scripts, a service running on the computer or other features of Debian. Those apps may not work here.

### From a file

**A double-click on an AppImage, a `.deb` or a `.rpm`** opens [a wizard](DESIGN.md#install-an-app) that installs the app. Doma knows such a file by what is in it, and not by its name. The app is in the Start menu afterwards and opens in a room.

- **Nothing of it runs outside of its room,** and its install scripts never run.
- **It can be in your profile,** if the same file is at an address on the internet. The profile gets the address and the SHA-256 of the file, and never the file. Another computer downloads it from there, and doesn't install it if it is another file by now. Without an address, the app stays on this computer.
- **Firefox often knows the address,** because its history says where a download came from. Doma reads that on this computer and only for this file. A few other browsers write the address on the file itself. Otherwise you paste it. It has to begin with `https://` and can't have a name or a password in it.
- **A newer file updates the app.** It keeps its home folder and your answers. If the address in the profile was on another site, the wizard says so before you update.
- **It opens its own links,** such as `claude://` for Claude, so a browser can lead back to it after a sign-in. An isolated browser that is open already knows that from its next start on. The app gets no files and no addresses that many apps share, such as `https`, `mailto` and `ssh`. This goes for Debian packages, too.
- **The first one takes a while.** Such apps expect the libraries of a usual Linux, and Doma gets those once. They take 1.5 GB.
- **Doma keeps a copy of the file,** because its maker can delete it. It is in `~/.local/share/doma/downloads`.
- **Doma doesn't look for newer versions.** You download the newer file yourself.
- **Remove** in Software takes the app away, with its settings and Doma's copy of the file. Your files stay, and so do the answers. If you open the same file again, they count again.

Nobody vouches for such a file. That is what the room is for.

### Why Flathub alone isn't enough

This is what its 100 most popular apps were allowed on 27 December 2026:

| They may | Apps |
| --- | --- |
| Read and write all of your files | 36 |
| Read all of your files | 6 |
| Use some of your folders | 32 |
| Use none of your folders | 26 |
| Start programs outside of their sandbox, counted separately | 14 |

These lists also say whether an app needs the network, sound or other devices. Of all that, Doma uses only that an app needs no internet.
