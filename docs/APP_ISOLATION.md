# App isolation

On a phone, an app can't read your photos until you allow it. On a computer, every app you start can read everything that you can. Doma should be closer to the phone.

**None of it is built yet.** On 27 December 2026, the owner agreed to [the sources](#where-apps-come-from) and [the order](#the-order), and on 28 December to [what an app may do](#what-the-owner-decided). How the isolation works inside is [proposed](DECISIONS.md#filled-in-by-these-docs). It builds on the app layer, the first step to [fast changes](FAST_CHANGES.md#1-apps-get-a-layer-of-their-own).

This page says what you see and what was decided. [How it works inside](APP_ISOLATION_DESIGN.md) is for whoever builds it, and [every option that was shown](APP_ISOLATION_OPTIONS.md) is kept, too.

## How it should feel

1. You install an app and open it. It has a home folder of its own, and yours isn't in it.
2. At this first start, one window asks what it may do. It is filled in with careful answers, so **Start** is enough.
3. You open a file with **File › Open**. The dialog is Doma's, so the app gets the file that you chose, and nobody asks anything.
4. The app looks at a picture by itself. It has to wait, and Doma asks: may it?
5. Doma remembers the answer. You can change it later, in the app's properties or in Control Panel.

**You have the last word,** as [everywhere in Doma](SECURITY.md#rules). An app can be allowed everything with one click, and nothing asks for a password.

## What the owner decided

On 28 December 2026:

- **It comes with version 0.3.0,** together with the [app layer](FAST_CHANGES.md). There is no version 0.2.4.
- **A new app may do nothing, but it can ask.** The window with all rights comes at the first start of the app, not at installation.
- **Ask means each one.** Each internet address, each file or folder and each program is a question of its own. You can give an app a single file, and only for reading.
- **Other programs count too,** and not only links that open in another app: `ffmpeg`, `bash` and `grep`, console programs included. What came together with the app may start from the beginning, because it can reach only what the app can. All of it is listed, and each helper can be changed to **Ask me** or **Don't allow**.
- **Recording the screen** is asked each time for some apps, such as Zoom, and allowed for good for others, such as OBS.
- **Every answer can be changed,** at two places: in the properties of the app, and on a page in Control Panel with the answers of all apps together, "so I don't have to look through apps to find out where I gave internet access or what can read this my secret folder". Addresses can be added by hand, also with a wildcard such as `*.blender.org`.
- **Open in VM** starts something suspicious in a [small virtual machine](#in-a-vm), which is gone afterwards and starts in less than a second.
- **An app that brings a file for the system** waits for the build, as the app layer does it already.
- **Software has only Install and Remove,** no Try.
- **A history of what apps did to files** is [planned](FILE_HISTORY.md), and not for the nearest releases.

## The windows

The owner chose these on 28 December 2026. They are mock windows: the names and answers in them are made up, and nothing behind them is built. [`app_permissions.rs`](../crates/toolkit/examples/app_permissions.rs) draws them. All of them side by side are in [one picture](../design/app-permissions.png).

### The first start of an app

![The first start of Blender: a table with No, Ask and Yes](images/app-isolation/first-start.png)

It comes once for each app, when you open it for the first time.

| Control | What it does | Chosen at the start |
| --- | --- | --- |
| **Internet** | The addresses of the internet | **Ask** |
| **Devices at home** | Router, printer, TV and other computers at home | **No** |
| **Your folders** | Your files and folders | **Ask** |
| **Other programs** | Programs that didn't come with the app | **Ask** |
| **Screen** | Screenshots and recording | **Ask** |
| **Camera** | | **No** |
| **Microphone** | | **No** |
| **No**, **Ask**, **Yes** | Never, a question for each one, or always | |
| **Start** | Saves the answers and starts the app. It is the default button | |
| **Cancel** | The app doesn't start (proposed) | |

### An app wants a file

![GIMP wants to open sea.png in Pictures](images/app-isolation/ask-file.png)

It comes when an app with **Ask** opens a file or folder of yours by itself, without **File › Open**. The app waits until you answer.

| Control | What it does | At the start |
| --- | --- | --- |
| **It may also change it** | Adds changing to reading | Off |
| **Only until GIMP is closed** | The answer ends with the app | Off |
| **Only this file** | The app may read this file. It is the default button | |
| **All of Pictures** | The app may read the whole folder | |
| **Don't allow** | The app gets an error, and Doma remembers the no | |

The two boxes count for both yes buttons. An empty folder instead of yours, or files that you choose, are given in the app's properties.

### The properties of an app

The properties have the tabs **General**, **Internet**, **Folders**, **Programs** and **History**, and **OK**, **Cancel** and **Apply** as every property sheet. You reach them from the app, and from the page in Control Panel. Each of the three middle tabs says at the top what happens with everything that isn't in its list.

![The tab Internet of Blender's properties](images/app-isolation/props-internet.png)

| Control | What it does |
| --- | --- |
| **Other addresses** | What happens with an address that isn't listed: **Ask me** at the start |
| The list | **Address**, **Answer** (**Yes** or **No**) and **Last used**. A `*` stands for any front part, such as `*.blender.org` |
| **Add**, then **Allow** or **Don't allow** | Puts a typed address into the list |
| **Change…**, **Remove** | Changes or forgets the chosen line |

![The tab Folders of Blender's properties](images/app-isolation/props-folders.png)

| Control | What it does |
| --- | --- |
| **Other files and folders** | **Ask me** at the start |
| The list | **File or folder**, **May** (**Read**, **Read and change**, **Empty folder** or **No**) and **Last used**. **Empty folder** shows the app an empty one in place of yours |
| **Add file…**, **Add folder…** | Gives a right before the app asks |
| **Change…**, **Remove** | Changes or forgets the chosen line |

![The tab Programs of Kdenlive's properties](images/app-isolation/props-programs.png)

| Control | What it does |
| --- | --- |
| **What came with it** | **Allow** at the start. **Ask me** makes each helper a question |
| **Everything else** | **Ask me** at the start |
| The list | **Program**, **From** (the app itself or **Your apps**), **Answer** and **Last started** |
| **Allow**, **Don't allow**, **Ask me** | The answer for the chosen program |

The tab **General** was shown only in an [earlier picture](APP_ISOLATION_OPTIONS.md#6-where-do-you-see-and-change-it-all), with a list for each right, **Allow everything** and **Forget all answers**. The owner wants properties for each app, but hasn't seen that tab again since the other windows were chosen. **History** belongs to the [later plan](FILE_HISTORY.md) and has no picture.

### App Permissions in Control Panel

![App Permissions: what it is about on the left, every answer on the right](images/app-isolation/cp-by-kind.png)

| Control | What it does |
| --- | --- |
| **What**, on the left | **Internet**, **Folders and files**, **Other programs**, **Devices at home**, **Screen**, **Camera**, **Microphone**, **Clipboard** |
| The list on the right | Every answer of every app for that kind. For folders: **Folder or file**, **App**, **May**. The other kinds have no picture yet |
| **Add…**, **Change…**, **Remove** | The same answers as in the app's properties |
| **Close** | |

It also gets a **search field**, which isn't in the picture. Typing the name of a folder shows who can reach it.

### The properties of a folder

![The tab Apps of the folder Secret](images/app-isolation/folder-apps.png)

In Explorer, **Properties** of a folder has the tab **Apps**.

| Control | What it does | At the start |
| --- | --- | --- |
| The list | Every app with an answer for this folder: **App**, **May**, **Last used** | |
| **Add…**, **Change…**, **Remove** | Gives, changes or forgets a right | |
| **No app may ask for this folder** | The folder stays out of every question | Off |

### Open in VM

![Open free-converter.AppImage in a VM?](images/app-isolation/open-in-vm.png)

It comes when you open a downloaded app.

| Control | What it does | At the start |
| --- | --- | --- |
| **With internet** | The machine gets a network | Off |
| **Open in VM** | Runs it in the machine. It is the default button | |
| **Open without VM** | Runs it as an isolated app on your computer | |
| **Cancel** | Nothing runs | |

## Windows without an approved picture

The answers need these, too. The pictures are the closest that were shown. **Show the owner options before you build one of them.**

| Case | Closest picture | What is missing |
| --- | --- | --- |
| An app with **Ask** wants an internet address | ![Calculator Plus wants to use the internet](images/app-isolation/internet-first-try.png) | It was drawn before the answer for each address. It names one address, and its choices are **No**, this address only, or everything |
| An app wants to open a link or a file in another app | ![Telegram wants to open a page in Firefox](images/app-isolation/open-other-app.png) | The owner agreed to a question for each pair of apps, with **Don't ask again** |
| A program is about to start | ![Kdenlive wants to start ffmpeg](images/app-isolation/ask-helper.png) | It shows a helper. For a program from outside, the sentence about what came with the app has to change |
| An app wants to record the screen | ![OBS Studio wants to record your screen](images/app-isolation/screen-choose.png) | A way to allow it for good, which the owner asked for |
| An app fails because of an old no | ![A balloon: Krita couldn't read Documents](images/app-isolation/blocked-balloon.png) | Proposed, and not objected to |

Also without any picture: the question for camera, microphone and devices at home, a way to turn camera and microphone off for all apps, and the sign in the tray while something is recorded.

## Rules for the questions

Proposed to the owner as built in, without an objection:

- **Nobody can fake them.** Doma draws them above everything, no app can cover them or click in them, and the buttons wait a moment so that you don't hit one while typing.
- **No nagging.** One question at a time, only from an app that you can see, and none after a second no.
- **You hear about a no.** If an app fails because of an old answer, Doma says so once.

## In a VM

Isolated apps still share one Linux kernel with everything else, and a mistake in there can let them out. A virtual machine has a kernel of its own. It has to be small and start in less than a second.

**That looks realistic.** On 28 December 2026, QEMU with the normal kernel of Fedora took 0.7 seconds on the owner's computer from the command until the first program had run and the machine was off again. There was no window and no app in it yet. The owner agreed to crosvm as the program that runs the machine, because it can show the windows of its apps among yours and use the graphics card. How quickly crosvm opens a real app has to be measured first. [The comparison](APP_ISOLATION_OPTIONS.md#6-which-program-runs-the-small-vm) has the other programs.

## What it can't do

- **It doesn't make an app honest.** What you let it read, it can send away if it also has the internet.
- **Terminal and code editors need nearly everything** to be of any use.
- **Some apps look for files by themselves.** A project in Blender or Kdenlive names its pictures and films, and the file dialog knows nothing of them. So there will be questions.
- **A mistake in Linux itself** can open the room. Only the VM helps against that.

## Where apps come from

| Source | Used | Why |
| --- | --- | --- |
| nixpkgs | First, as today | Built and signed by one project, and pinned by `flake.lock` |
| [Flathub](https://flathub.org/) | Second | Many makers publish there themselves, and every app says what it needs |
| A downloaded AppImage, `.deb` or `.rpm` | Third, always isolated | Some apps are nowhere else. Doma unpacks them and never runs their install scripts |
| The [AUR](https://aur.archlinux.org/) | No | Build scripts by anybody, which nobody reviews. Nami [tried the 275 most used](https://namios.dev/docs/nami/aur), and 38 couldn't be built |
| Homebrew | No | Its apps with windows are for the Mac |

Everything is pinned by a hash, so that two computers get the same. But a hash doesn't bring back a file that its maker has deleted. For downloads, Doma should be able to keep a copy.

**Flathub alone isn't enough.** This is what its 100 most popular apps were allowed on 27 December 2026:

| They may | Apps |
| --- | --- |
| Read and write all of your files | 36 |
| Read all of your files | 6 |
| Use some of your folders | 32 |
| Use none of your folders | 26 |
| Start programs outside of their sandbox, counted separately | 14 |

These lists are still a good start: they say whether an app needs the network, sound or other devices. Doma can use them for the same apps from nixpkgs.

## The order

1. **A prototype of the question,** with a browser, GIMP and a game. [What it has to answer](APP_ISOLATION_DESIGN.md#the-prototype).
2. **Downloads and Flathub,** isolated from the first day.
3. **Apps from nixpkgs,** once the question has proved itself.
