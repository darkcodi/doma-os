# App isolation: every option that was shown

On 28 December 2026, the owner was shown two pages of questions about [app isolation](APP_ISOLATION.md): nine, and then six. This page keeps every option, also those that weren't chosen, with what spoke for and against it and what the owner answered. The pictures are mock windows with made-up names and answers. At the end are the other systems that were [looked at](#ideas-from-other-systems).

What was decided and built is on [the first page](APP_ISOLATION.md). Where this page says something else, it is history.

## What is possible

Each app gets a closed room with only its own things in it. Everything else has a door, and Doma decides who opens it. This table was shown to the owner before the questions.

| An app and… | Today | With isolation, and where the idea is from |
| --- | --- | --- |
| **Your folders** | Reads and changes all of them | Sees none. File › Open is Doma's window, so choosing a file there is the yes, as on macOS. If the app looks into a folder by itself, it waits and Doma asks |
| **Internet** | Everywhere | Off, on, or only certain addresses. An app without it finds no connection, as in GrapheneOS, so it doesn't crash |
| **Devices at home** | Reaches your router, printer and TV | A question of its own, as on the iPhone |
| **Other programs** | Starts any of them | Sees only what belongs to itself. Nix knows exactly what that is, so the rest of the system isn't in the room. Opening a link in another app is a question |
| **Data of other apps** | Reads it, even your browser's cookies | Not there. Each app has a home folder of its own, as on phones |
| **Screen** | Shared through a dialog, but old X11 apps see each other's windows | One window or the whole screen, chosen each time, with a sign in the tray. Each X11 app gets an X server of its own |
| **Clipboard** | Read by whichever app is in front | Handed over only when you paste, as in GrapheneOS |
| **Camera, microphone** | Used by any app | Asked, with a sign in the tray while they are on, and one switch for all apps, as in Android |
| **Keys you press** | X11 apps can listen to each other | Only what you type into its own window. Keys that work everywhere need a yes |
| **System services** | Talks to all of them | Only to the few it needs, as in Flatpak |
| **What it did** | Nobody knows | A list for each app: folders, addresses, camera, when. As in Apple's privacy report, and it stays on your computer |

The agent said that it would build three things in without a question, and no objection came: questions can't be faked, no nagging, and you hear about a no.

![A balloon: Krita couldn't read Documents](images/app-isolation/blocked-balloon.png)

**What no option can do.** An app can send away whatever you let it read, if it also has the internet. Terminal and code editors need nearly everything to be useful. And a mistake in Linux itself can open the room. Only a separate computer inside of yours (question 7) helps against that.

**"Needs the system" is something else.** It is about how an app gets onto the computer: a few bring a small file that Linux reads only from the system itself, so they take a build. What an app may do once it runs doesn't depend on how it was installed.

## The first page

### 1. How strict is Doma from the start?

This is the rule for a newly installed app. It can always be changed for one app.

![What a new app may do, with three choices](images/app-isolation/new-app-rule.png)

| Option | What | For | Against | The agent's choice |
| --- | --- | --- | --- | --- |
| **A. Nothing, and nobody asks** | An app gets only what you switch on yourself | The strictest, and never a question | Apps look broken until you find the switch | No, but as a choice for people who want it |
| **B. Nothing, but it can ask** | An app starts with nothing and asks for each thing when it first needs it | Safe, and you decide when you know why it asks | A few questions on the first day with each app | **Yes** |
| **C. Everything** | As today, but Doma shows what the app uses | Nothing breaks | Protects nothing until you act | No. It should be possible for a single app, such as an editor |

**The owner:** B. A new app starts with nothing, but can ask.

### 2. An app looks into a folder by itself

File › Open never asks. This window is only for apps that go looking on their own.

### A. Three buttons

![A. Three buttons](images/app-isolation/folder-three-buttons.png)

- **What:** A short question, as on macOS.
- **For:** Read and answered in two seconds.
- **Against:** It's all or nothing. Whoever is in a hurry gives the whole folder away.
- **The agent's choice:** No.

### B. The small answers, too

![B. The small answers, too](images/app-isolation/folder-choices.png)

- **What:** You can give single files, only reading, or an empty folder for apps that insist on a yes.
- **For:** A careful answer is as easy as a careless one. Phones have moved this way since 2020.
- **Against:** More to read. It comes once for each app and folder.
- **The agent's choice:** Yes.

**The owner:** neither as drawn. The question needs finer choices, such as read-only for one file, and picture B was too full. This led to [question 1 of the second page](#1-an-app-wants-a-file-or-a-folder).

### 3. When do you decide about the internet?

### A. Before the first start

![A. Before the first start](images/app-isolation/internet-at-install.png)

- **What:** A list at installation, filled in with safe answers.
- **For:** Everything at one moment, and no surprise later.
- **Against:** You decide before you know the app, and one more window stands between you and it.
- **The agent's choice:** No. The same list is on the app's page, for whoever wants it.

### B. At the first try

![B. At the first try](images/app-isolation/internet-first-try.png)

- **What:** Each app starts offline. When it first wants to connect, Doma asks.
- **For:** You notice who wants the internet. A calculator that does is worth knowing about.
- **Against:** One more question for each app. The app may show "no connection" until you answer.
- **The agent's choice:** Yes.

### C. For each address

![C. For each address](images/app-isolation/internet-addresses.png)

- **What:** Every new address is a question or a line in this list, as in Little Snitch for the Mac.
- **For:** The finest control, and you see whom an app talks to.
- **Against:** A browser would ask all day, and many addresses are hard to judge.
- **The agent's choice:** Yes, as a tab behind B that you open when you want. Asking for each address is off at first.

**The owner:** a window with all rights at the first launch of an app, not at installation, plus a question for each internet address and for each file or folder, plus the list of all allowed and denied addresses in the app's properties, where some can be added by hand, also with wildcards. Every security decision can be changed later, in the app's properties and in one place in Control Panel.

### 4. An app wants to open another one

A link can carry data out, even from an app without internet. So this door matters.

### A. Ask once for each pair

![A. Ask once for each pair](images/app-isolation/open-other-app.png)

- **What:** The first time Telegram opens something in Firefox, Doma asks and shows the address.
- **For:** You know which apps work together. It's what you asked for.
- **Against:** A question after a click that seemed clear.
- **The agent's choice:** Yes, with "Don't ask again".

**B. Ask only if you didn't click.** No picture: it is the same window, but it comes only when the app acts by itself. After a click in the app, the link just opens. For: hardly ever seen. Against: Doma can't know what the click was meant for, so a bad app can use any click. The agent's choice: no, but it's the comfortable way.

**The owner:** A, a question for each pair of apps, and also for every other program, console programs included: `ffmpeg`, `bash`, `grep`.

### 5. Screenshots and recordings

### A. Ask each time, and you choose what

![A. Ask each time, and you choose what](images/app-isolation/screen-choose.png)

- **What:** You pick a window or the whole screen. A sign in the tray shows that it runs, and a click there ends it.
- **For:** No app keeps this right, and the choice is made where you need it.
- **Against:** A window before each recording.
- **The agent's choice:** Yes.

### B. Only in Control Panel

![B. Only in Control Panel](images/app-isolation/screen-refused.png)

- **What:** The app gets a no, and Doma tells you where the switch is, as on macOS.
- **For:** Nobody says yes by accident.
- **Against:** You leave a call to look for a switch, and afterwards the app may always record.
- **The agent's choice:** Only for apps that should record without asking, such as a tool for screenshots.

**The owner:** asked each time for some apps, such as Zoom, and allowed for good for others, such as OBS.

### 6. Where do you see and change it all?

### A. One table with all apps

![A. One table with all apps](images/app-isolation/cp-apps-table.png)

- **What:** A page in Control Panel: a line for each app, a column for each right.
- **For:** You see at once who has the camera. Two switches turn camera and microphone off for all.
- **Against:** Only short words fit. Many apps make a long list.
- **The agent's choice:** Yes, as the first page.

### B. A page for each app

![B. A page for each app](images/app-isolation/app-page.png)

- **What:** Everything about one app, with tabs for addresses, folders and what it did.
- **For:** Room for every detail, and one button to forget all answers.
- **Against:** No view across apps.
- **The agent's choice:** Yes, too. A double click in A opens it.

**The owner:** both, per-app properties and everything together in Control Panel. How the page in Control Panel looks was asked again as [question 5](#5-all-answers-in-one-place-in-control-panel).

### 7. A throwaway computer for things you don't trust?

### A. Yes, for single files and apps

![A. Yes, for single files and apps](images/app-isolation/throwaway-computer.png)

- **What:** The app runs in a small virtual computer without your files, and everything is gone afterwards. Qubes OS and Windows Sandbox do this.
- **For:** The strongest wall there is. A mistake in Linux isn't enough to get out.
- **Against:** Takes seconds and much memory, and 3D is slow.
- **The agent's choice:** Yes, but as the last step.

**B. No, the closed room is enough.** No picture: all apps are isolated in the same way. For: less to build and to explain. Against: nothing for the really suspicious download. The agent's choice: fine for the first version.

**The owner:** A. The button is called **Open in VM**. The machine has to be very lightweight, a microVM, and start in less than a second.

### 8. Apps that bring a file for the system

This is about the app layer, and only about how long an installation takes. 296 packages have such a file. Without it, KeePassXC and Bitwarden would ask for the master password instead of your sign-in password. Signal could chat, but probably not export chats or link a device. GParted and Steam wouldn't work. No pictures: nothing looks different.

| Option | What | For | Against | The agent's choice |
| --- | --- | --- | --- | --- |
| **A. The whole app waits for the build** | As it is built now | Everything in the app works from the first moment. It's tested | Signal and KeePassXC take as long as before | **Yes, for the start** |
| **B. The app at once, its file later** | KeePassXC, Bitwarden and Signal open within seconds, and the file comes with the next build | Fast for nearly everything | Until then something is missing, and Doma has to say so. Each app has to be tried without its file | As a later step |

**The owner:** A.

### 9. Are the new words of the app layer all right?

| Words | Where |
| --- | --- |
| *Downloading* · *Being removed* | Software and Your changes, at an app |
| *Getting Blender ready* · *Taking Krita out* · *Getting your apps ready* | Beside the progress bar in Software, and at the icon in the tray |
| *Doma couldn't go to “Add Blender”, which was chosen before the start. It took too long.* | In the tray and in Your changes, after you have signed in |
| *Doma couldn't return from the earlier version.* | At the same places |
| *The download broke off. The setup is in your profile already, but its apps are still missing.* | After Use on This Machine |
| *A program wants to install Krita* | The prompt, if a program from outside Doma asks for an app |

**The owner:** fine. With these answers, the owner also decided that Software has only Install and Remove, and no Try.

## The second page

### 1. An app wants a file or a folder

Doma knows which file the app is trying to open, so it can offer exactly that one. In all four, you can give one file only for reading.

### A. The buttons say what

![A. The buttons say what](images/app-isolation/ask-file.png)

- **What:** One click gives this file for reading. The two boxes add changing, or make it end with the app.
- **For:** The careful answer is the first button and needs one click. All the usual cases fit into this small window.
- **Against:** Other files, or an empty folder, are only in the app's properties.
- **The agent's choice:** Yes.

### B. One sentence

![B. One sentence](images/app-isolation/ask-file-sentence.png)

- **What:** Three lists make a sentence: what it may do, with what, and for how long.
- **For:** The smallest window with every case in it, also other files and an empty folder.
- **Against:** The choices are hidden until you open a list. The whole folder takes three clicks.
- **The agent's choice:** My second choice.

### C. The folder itself

![C. The folder itself](images/app-isolation/ask-file-folder.png)

- **What:** You see what is in the folder and give each file its own right.
- **For:** The finest control, also for several files at once.
- **Against:** As full as the window you didn't like, and slow for a folder with 3,000 pictures.
- **The agent's choice:** Not as a question. It's how "Add file…" in the app's properties can look.

### D. Small, with More

![D. Small, with More](images/app-isolation/ask-file-small.png)

![D. Small, with More](images/app-isolation/ask-file-more.png)

- **What:** Two buttons at first. More >> opens everything.
- **For:** The calmest window of all, and nothing is missing.
- **Against:** You have to open it for a whole folder, which is common. Then it's the full window again.
- **The agent's choice:** No, A does the same without a second step.

**The owner:** A.

### 2. The first start of an app

It comes once for each app, already filled in with careful answers.

### A. Lists

![A. Lists](images/app-isolation/first-start-lists.png)

- **What:** Each line has a list with its own words.
- **For:** It says exactly what "Ask" means: for each address, each file, each program.
- **Against:** Each change takes two clicks.
- **The agent's choice:** No.

### B. A table

![B. A table](images/app-isolation/first-start.png)

- **What:** Three columns: No, Ask, Yes.
- **For:** You see everything at once and change it with one click. It's read in a few seconds.
- **Against:** The words can't say more than No, Ask and Yes. The details are in the app's properties.
- **The agent's choice:** Yes.

**The owner:** B.

### 3. Programs that an app brings along

The owner wanted a question for `ffmpeg`, `bash` and `grep` too, and it can be done: Linux can hold a program before it starts. But many apps start such helpers all the time, some of them before their window opens. These helpers sit in the same closed room and can reach only what the app itself can. Programs from outside are always a question.

### A. Ask for each helper

![A. Ask for each helper](images/app-isolation/ask-helper.png)

- **What:** Each helper is a question at its first start, with the whole command.
- **For:** You see everything, exactly as you said.
- **Against:** Kdenlive could ask several times before you see its window. A no often breaks the app and protects nothing more.
- **The agent's choice:** As a choice for each app, but not from the start.

### B. Allow its own helpers, ask for the rest

![B. Allow its own helpers, ask for the rest](images/app-isolation/props-programs.png)

- **What:** What came with the app may start, and it's all in this list. Anything else is a question. One switch at the top turns it into A.
- **For:** Few questions, and each one matters.
- **Against:** You don't hear of a helper unless you look.
- **The agent's choice:** Yes.

**The owner:** B. The app's own helpers are allowed from the start, but each is visible in the properties and can be changed to Ask or Deny.

### 4. The properties of an app

All answers of one app, and you can add your own. The question was whether this is what the owner meant.

### Internet

![Internet](images/app-isolation/props-internet.png)

- **What:** All addresses with their answers. You can add one by hand, also with a wildcard.
- **For:** Allowed and denied are in one list, and you see when each was last used.
- **Against:** An app can reach an address without a name, only by its number. Then the list can show only the number.
- **The agent's choice:** Yes.

### Folders

![Folders](images/app-isolation/props-folders.png)

- **What:** All files and folders with their rights.
- **For:** You can prepare an app before it asks.
- **Against:** None that the agent knew of.
- **The agent's choice:** Yes.

**The owner:** yes to both tabs.

### 5. All answers in one place, in Control Panel

It should answer two questions quickly: where did I allow the internet, and who can read my secret folder?

### A. A table of apps

![A. A table of apps](images/app-isolation/cp-apps-table.png)

- **What:** A line for each app, a column for each right.
- **For:** You see everything on one page.
- **Against:** It says only "2 addresses" or "Projects". For the secret folder, you would have to open each app.
- **The agent's choice:** No, or as a second tab.

### B. Sorted by what it is about

![B. Sorted by what it is about](images/app-isolation/cp-by-kind.png)

- **What:** On the left what it is about, on the right every answer for it.
- **For:** A click on Internet or on Folders answers each of the two questions. macOS and phones do it like this, so people know it.
- **Against:** To see one app as a whole, you go to its properties.
- **The agent's choice:** Yes.

### C. One long list with a search

![C. One long list with a search](images/app-isolation/cp-one-list.png)

- **What:** Every answer is a line. You search for a word, an app or a kind.
- **For:** Typing "secret" is the quickest way of all. New answers can be on top.
- **Against:** Without a search it's hundreds of lines.
- **The agent's choice:** No, but B should get its search field.

### And also: in the properties of the folder

![And also: in the properties of the folder](images/app-isolation/folder-apps.png)

- **What:** Right-click a folder in Explorer, then Properties. It lists the apps that can reach it. The box at the bottom keeps the folder out of every question.
- **For:** The answer is where the folder is, without a way through Control Panel.
- **Against:** A third place that shows the same answers.
- **The agent's choice:** Yes, together with B.

**The owner:** B, plus the tab in the folder's properties.

### 6. Which program runs the small VM?

The agent measured the simplest case on the owner's computer: QEMU with Fedora's normal kernel took 0.7 seconds until its first program had run and the VM was off again. That was without a window, and the app's own start comes on top. So less than a second is realistic for the VM itself. The [numbers are with the design](APP_ISOLATION_DESIGN.md#the-vm).

![Open free-converter.AppImage in a VM?](images/app-isolation/open-in-vm.png)

| Program | Made for | Start | Windows of its apps, and the graphics card | Written in |
| --- | --- | --- | --- | --- |
| **crosvm** | Linux and Android apps on ChromeOS | Not measured yet | [Yes](https://crosvm.dev/book/devices/wayland.html), the windows appear among yours | Rust |
| **libkrun** with muvm | Single apps and containers | Not measured yet | [Yes](https://github.com/AsahiLinux/muvm), but only with some graphics cards | Mostly Rust |
| **Cloud Hypervisor** | Servers | Under 0.1 s, says the project | [Windows as an experiment](https://github.com/microvm-nix/microvm.nix) on NixOS | Rust |
| **Firecracker** | Servers, at Amazon | 0.125 s, says the project | No, and it can't share a folder either | Rust |
| **QEMU** | Everything | 0.7 s, measured here | Yes, but usually as one large screen | C, and much larger than the others |

The agent's choice: crosvm. ChromeOS uses it for exactly this, windows of Linux apps among the others. libkrun is second. Firecracker starts quickly, but it can't show a window. Still open: how quickly crosvm opens a real app on the owner's laptop.

**The owner:** crosvm.

## Ideas from other systems

An agent looked at what phones and computers do, in December 2026. These are its findings as it wrote them. "Doma's plan" and "for Doma" are its suggestions and **not decisions**. "From memory" and "my inference" mark what it didn't read in a source.

### No internet looks like a broken connection, not like a refusal

- **From:** GrapheneOS, Network permission (current feature page, read December 2026)
- **What it does:** Every app has a Network switch that blocks direct and indirect access, and localhost too. When it is off, the system says that the network is down, returns connection errors instead of permission errors, and skips jobs that need the network.
- **What the user sees:** The switch is on the page that confirms an installation, so you decide before the first start. After that it is on the app's permission page. There is no question at the first connection.
- **Good:** Apps behave as on a plane instead of crashing. For Doma (my suggestion): start the app in a network namespace of its own with no way out, and let the portal's network status say 'offline'. For 'ask me', the app starts offline and Doma asks at its first attempt: 'Firefox wants to use the internet' with Always, Only this time, No.
- **Bad:** GrapheneOS leaves it on by default, because so many apps expect a network. An app without network can still send something away through another program, for example by opening a long web address in the browser. So opening links has to count as reaching the internet.
- **Source:** <https://grapheneos.org/features> (read in the source)

### Say yes, but show an empty folder (Storage Scopes)

- **From:** GrapheneOS, Storage Scopes and Contact Scopes (current usage guide)
- **What it does:** The app is told that it has all the storage rights it asked for, but it sees only the files that it made itself. You can add single files or whole folders, and it then sees those too.
- **What the user sees:** On the app's page, you turn on Storage Scopes instead of giving the permission, and add files or folders with the normal file dialog. For contacts it is one number, one person or one group, always read-only.
- **Good:** This solves the worst case, the app that refuses to work without the right. For Doma: a third answer beside Allow and Don't allow, such as 'Show it an empty Downloads'. The app gets a folder of its own mounted at ~/Downloads, and what you choose appears in it.
- **Bad:** After uninstalling and installing again, the app no longer sees its own old files. The app can't tell you that something is hidden, so people wonder where their files are. Doma has to show in the file dialog and on the app's page that the folder is a stand-in.
- **Source:** <https://grapheneos.org/usage> (read in the source)

### The question itself offers 'only these files'

- **From:** iOS 14 (2020), Android 14 (2023)
- **What it does:** When an app asks for the whole library, the system's question has a third answer that opens a picker, and the app then sees only what was picked. Old apps need no change: they get the right, but the library holds only the chosen items.
- **What the user sees:** Android: 'Allow Gallery to access photos and videos on this device?' with 'Select photos and videos', 'Allow all' and 'Don't allow'. Later it is 'Select more' and 'Don't select more'. iOS has 'Select Photos' beside full access and no access.
- **Good:** The small answer is as easy as the big one. For Doma: the question about Pictures has 'Choose files…', which opens Doma's own file dialog. The chosen files are then put into the app's view of that folder.
- **Bad:** Old apps don't know that the list is partial and show a nearly empty gallery. On Android, the choice expires for apps that haven't been adapted, so they ask again. In a folder that changes daily, such as Downloads, single files are the wrong unit.
- **Source:** <https://developer.android.com/about/versions/14/changes/partial-photo-video-access> (read in the source)

### Only this time, and only while using the app

- **From:** Android 11 (2020) for 'Only this time'. iOS has 'Allow Once' and 'While Using the App'
- **What it does:** A one-time right lasts while the app is visible, and for a short time after it goes to the background. When it is taken back, the app's process is ended, and the next use asks again.
- **What the user sees:** Android: 'Allow Maps to access this device's location?' with 'While using the app', 'Only this time', 'Don't allow'. The way to 'Allow all the time' is only in the settings: 'This app wants to access your location all the time, even when you're not using the app. Allow in settings.'
- **Good:** Trying something costs nothing, because the right disappears by itself. For Doma: 'Only this time' means until the app's last window is closed, which the session manager knows. For camera, microphone and location, 'while in use' means that a window of the app is on screen, or that Doma shows a sign for it.
- **Bad:** On a desktop, 'visible' is less clear: music players, downloads and calls run on behind other windows. Phones solve that with a permanent notification, so Doma needs an equivalent. 'Only this time' for a folder is annoying in apps that are started ten times a day.
- **Source:** <https://developer.android.com/training/permissions/requesting> (read in the source)

### After two refusals, the question never comes back

- **From:** Android 11 and later. HarmonyOS and OpenHarmony already stop after one refusal. iOS 14 and later for apps in the background
- **What it does:** Android takes a second 'Don't allow' as 'don't ask again', and further requests are refused without a dialog. iOS refuses a request for the local network from an app in the background without asking and without remembering it, and asks when the app is in front again.
- **What the user sees:** Android's button becomes 'Don't allow & don't ask again'. After that, the only way is the app's page in the settings.
- **Good:** An app can't wear you down, and no question appears about something that you aren't doing. For Doma: at most one question at a time, only for an app with a window in front, and the app's page shows 'Refused, no longer asks' with a button to change it.
- **Bad:** People forget the refusal, and months later the app seems broken. Google now resets the counter for the local network, so that apps get another chance to explain. The refusal has to be easy to find, see 'Tell me what was blocked'.
- **Source:** <https://developer.android.com/training/permissions/requesting> (read in the source)

### The button is the permission

- **From:** HarmonyOS and OpenHarmony (SaveButton, PasteButton), iOS 15 LocationButton, iOS 16 paste button, Android 17 location button (2026)
- **What it does:** The app puts a button into its window that the system draws and checks, and a real click on it gives exactly that right for a short time. OpenHarmony refuses if the button is too small, too transparent, covered or cut off, checks that the click was real, and allows one save per click within 1 minute (10 seconds before API 20).
- **What the user sees:** A normal 'Save', 'Paste' or location button, and no question. SaveButton and Apple's location button ask once at the first click and never again.
- **Good:** The click says what you want at the moment that you want it, so nobody has to answer anything. Doma owns the toolkit and the compositor, so its own apps can have such buttons at once.
- **Bad:** Third-party Linux apps won't use it unless it becomes a portal or a Wayland protocol. The checks against faked buttons are most of the work. For foreign apps, take the click in Doma's own dialogs as the consent, as the file dialog already does.
- **Source:** <https://raw.githubusercontent.com/openharmony/docs/master/en/application-dev/security/AccessToken/security-component-overview.md> (read in the source)

### The clipboard opens only when you paste

- **From:** GrapheneOS Secure Paste (2026). Before it: Android 10 (only the app in front may read), Android 12 (a notice), iOS 16 (a question)
- **What it does:** An app can't read what another app has copied, only what it copied itself. The content is handed over when you choose Paste in the system's text menu, on the keyboard or with the shortcut.
- **What the user sees:** GrapheneOS: nothing at all when you paste, and a switch for each app plus one for the default. For comparison, Android only says afterwards: 'Gmail pasted from your clipboard'.
- **Good:** It protects passwords without a single question. For Doma: the compositor sees Ctrl+V, Shift+Insert and the middle click before the app does, and gives the clipboard to a sandboxed app only for a moment after one of them.
- **Bad:** Menus that an app draws itself (Edit › Paste) look like any other click to the compositor. GrapheneOS has the same trouble with Flutter apps and added a Paste button to its keyboard. Those apps need a fallback: a small question, or 'Always allow' for this app. Clipboard managers need full access.
- **Source:** <https://grapheneos.org/features> (read in the source)

### The home network is a question of its own, with a picker for one device

- **From:** iOS 14 (2020), macOS 15 (2024), Android 17 (2026)
- **What it does:** Reaching the router, printer, NAS or TV needs a second right besides the internet, checked deep in the network stack, so it covers every library. Whoever only wants one device uses the system's picker and needs no right at all.
- **What the user sees:** Android 17: 'Allow Home to find, connect to, and determine the relative position of nearby devices?', or a system list from which you choose one device. iOS asks the first time, with a sentence by the app's maker and 'Allow' or 'Don't Allow'. Printing and AirPlay go through the system and work without it.
- **Good:** It stops apps from mapping your home and attacking the router, while the internet still works. For Doma, three levels on one page: Nothing, Internet, Internet and home network. Printing and casting go through Doma's own services.
- **Bad:** Apps handle it badly: blocked TCP connections on Android usually end in a timeout. iOS may refuse the first attempt while the question is still open, so apps have to try again. Doma can do better if it holds the connection until you have answered.
- **Source:** <https://developer.android.com/privacy-and-security/local-network-permission> (read in the source)

### Sharing the screen: choose one app, each time, and always see that it runs

- **From:** Android 14 (one app), Android 15 (hidden content, stop at lock)
- **What it does:** There is no permanent right to record: each session needs a new consent, and a consent works once. While sharing, the contents of notifications and password fields are hidden, a chip in the status bar shows it, and it ends when the screen is locked.
- **What the user sees:** 'Share your screen with Meet?' with 'Share one app' or 'Share entire screen', and the warning 'When you're sharing your entire screen, anything on your screen is visible to Meet. So be careful with things like passwords, payment details, messages, photos, and audio and video.' Later: 'Sharing pauses when you switch apps', with 'Share this app instead' and 'Switch back'.
- **Good:** Doma has nearly all parts: the portal shares one window already, and only the compositor can make pictures. Missing are the chip in the taskbar with Stop, the end at lock, and black areas for notifications and password windows.
- **Bad:** Asking every time annoys people who share all day or use a remote desktop. For those, an 'Always allow' in Control Panel is needed, with a sign that stays visible. Password fields of foreign apps can't be recognized, so the app or the owner has to mark the window as private.
- **Source:** <https://developer.android.com/media/grow/media-projection> (read in the source)

### One switch for the camera and one for the microphone, for all apps, and a sign when they are used

- **From:** Android 12 (2021). A sign for location was added in Android 17
- **What it does:** A switch in the quick settings turns the device off for every app at once, whatever they are allowed, and apps then get a black picture or silence instead of an error. While an app uses one of them, an icon is in the bar, and a click names the app.
- **What the user sees:** Tiles 'Camera access' and 'Mic access'. If you start an app that needs one: 'Unblock device camera? This unblocks access for all apps and services allowed to use your camera.' The sign says 'Being used by Zoom' and, after it ended, 'Recently used by Zoom', with 'See recent access'.
- **Good:** The switch is a promise that is easy to understand. In Doma, both belong in the tray, as PipeWire is the only way to camera and sound for sandboxed apps. Black and silence keep apps running.
- **Bad:** It is software: whoever breaks the system can go around it, and so can programs outside of the sandbox. A person can forget the switch and look for a broken microphone, so the hint at the start of an app is part of the feature.
- **Source:** <https://developer.android.com/training/permissions/explaining-access> (read in the source)

### A report: who used what, and which addresses it called

- **From:** iOS 15.2 App Privacy Report (the version is from memory), Android 12 Privacy Dashboard
- **What it does:** The system writes down when an app used location, photos, camera, microphone or contacts, and which domains it contacted, for the last 7 days. Everything stays on the device and is encrypted.
- **What the user sees:** iOS has the parts 'Data & Sensor Access', 'App Network Activity', 'Website Network Activity' and 'Most Contacted Domains'. Android shows a timeline of the day for each kind of data.
- **Good:** It makes a yes checkable: you see that the notes app called eleven advertising domains, and turn its internet off right there. For Doma: a page in Control Panel and one tab for each app, with the answers beside the uses.
- **Bad:** The report itself is sensitive, because it says when you did what. It needs a short life and a Clear button. Names come from DNS requests, so an app with its own encrypted DNS shows only numbers (my inference). Few people look on their own.
- **Source:** <https://support.apple.com/en-us/102188> (read in the source)

### Tell me what was blocked, and let me change it there

- **From:** GrapheneOS (sensors, loading code, debugging)
- **What it does:** When a rule stops an app, a notification says so, names the app and what it tried, with the file's path where there is one. A click leads to the switch for this app, and the notice can be turned off.
- **What the user sees:** A notification that the app was blocked from sensors, from loading code or from native debugging. GrapheneOS says that this is what lets people turn things off for all apps and then on again for the few that need them.
- **Good:** It makes strict defaults bearable, because you don't have to guess why something fails. For Doma it is a balloon: 'Doma kept GIMP out of Documents', with Allow and Don't tell me again. It fits everything that isn't worth a question, such as reading the list of other apps.
- **Bad:** An app that tries every second would flood you, so there should be one balloon for each app and right, and the rest goes into the report. An app can also provoke the notice on purpose, to get a yes.
- **Source:** <https://grapheneos.org/features> (read in the source)

### Apps that you no longer use lose their rights

- **From:** Android 11 (2020), widened to hibernation in Android 12
- **What it does:** If nobody has opened an app for a few months, its rights go back to 'not allowed', it can't run in the background, and its temporary files are removed. Opening it wakes it up, but the rights have to be given again.
- **What the user sees:** 'Permissions removed for unused apps. Some apps haven't been used in a few months. Tap to review.' Each app has a switch 'Remove permissions if app isn't used', in newer versions 'Pause app activity if unused'.
- **Good:** Old answers clean themselves up. Doma needs no timer for it: when an app is started or Control Panel is opened, compare the date of the last start.
- **Bad:** Backup and sync programs are never opened, but have to work, so whatever runs in the background needs an exception. Whoever opens a tax program once a year answers everything again.
- **Source:** <https://developer.android.com/topic/performance/app-hibernation> (read in the source)

### Apps don't see each other, and only a visible app may open another one

- **From:** Android 10 (start from the background), Android 11 (package visibility)
- **What it does:** The list of installed apps is filtered, and an app has to name in its manifest which others it wants to find. An app without a visible window can't open a window or another app, which stops fake sign-in windows, advertising and hijacked clicks.
- **What the user sees:** On Android, nothing: a blocked start is only written to the log. From memory: iOS asks when one app opens another, with the text '"App" wants to open "Other app"' and the buttons Cancel and Open.
- **Good:** This is the owner's 'calling another program'. For Doma: inside the sandbox there are no other programs at all, and the only way out is one portal call, 'open this file or address'. Doma asks the first time for each pair: 'Slack wants to open Zoom', with Open, Always and No.
- **Bad:** Android's filter leaks: GrapheneOS says that apps in the same profile can still find each other in other ways. Helpers inside the app's own package (Steam and its games, an editor and its compiler) are not 'other programs' and must not cause questions.
- **Source:** <https://developer.android.com/guide/components/activities/background-starts> (read in the source)

### Protection against break-ins, with switches for each app

- **From:** GrapheneOS, Exploit protection
- **What it does:** Each app can be kept from loading code from memory, loading code from its storage, using the fast JavaScript compiler, and debugging. One switch, 'Exploit protection compatibility mode', turns off a group of memory protections for one app that can't cope with them.
- **What the user sees:** Settings › Apps › the app › Exploit protection, with single switches, a default for all apps, and a notification with the path when something was blocked.
- **Good:** It works against foreign attackers in honest apps, such as a broken picture in a viewer, where permissions don't help. For Doma: a seccomp filter and no writable folder with programs in it for each app, plus the one compatibility switch.
- **Bad:** Browsers, games with Wine, Java and everything with a fast interpreter need to make code in memory, so the default has to come from a list for each app. The words mean nothing to most people, so it belongs on an Advanced tab.
- **Source:** <https://grapheneos.org/features> (read in the source)

### One switch for dangerous days, with exceptions that you choose

- **From:** iOS 16 Lockdown Mode (2022, the year is from memory), Android 16 and 17 Advanced Protection (2025 and 2026)
- **What it does:** One switch turns on many restrictions at once: fewer file types and web features, no unknown devices while locked, and on Android also no apps from unknown sources. Apple allows exceptions for single apps and websites, while Android's page says that the parts can't be turned off one by one.
- **What the user sees:** iOS: Settings › Privacy & Security › Lockdown Mode › Turn On & Restart. The list of exceptions shows only apps that you have opened since then and that are affected. Notices say when something was limited.
- **Good:** For Doma: 'Strict' in Control Panel sets every app to ask, stops X11 apps, turns off the camera, microphone and home network, and refuses new USB devices while locked. Turning it off brings the old answers back. Apple's short list of only the affected apps is worth copying as it is.
- **Bad:** Take Apple's way and not Google's, because in Doma no choice is forbidden. A mode that breaks everyday things stays off, so it shouldn't be the excuse for weak defaults.
- **Source:** <https://support.apple.com/en-us/105120> (read in the source)

### A separate room for some apps

- **From:** Android 15 Private Space (2024), GrapheneOS profiles (up to 32)
- **What it does:** A second profile holds its own copies of apps with their own data, separate from the main one. When it is locked, its apps are stopped and disappear from the launcher, notifications and other apps.
- **What the user sees:** A container in the app list that you lock and unlock. It can be hidden completely. Since Android 16 QPR2, you can move files into it, and the originals are deleted after a successful transfer.
- **Good:** It is the honest answer to 'these apps shall know nothing of the others': GrapheneOS now leans towards more nested profiles instead of rules between single apps. For Doma: 'rooms' such as Work, Bank and Games, each with a home folder, clipboard and network of its own, and the name in the title bar.
- **Bad:** Apps in a locked room get no messages, and Android warns against putting medical apps there. Moving things between rooms is work. It is a second step, after the rules for single apps.
- **Source:** <https://source.android.com/docs/security/features/private-space> (read in the source)

### Three kinds of rights: given, asked, and only in the settings

- **From:** HarmonyOS and OpenHarmony (system_grant, user_grant, manual_settings since API 21). On its PCs, the user's folders are separate rights
- **What it does:** Harmless rights are given silently, private data is asked for in a dialog, and what can take over the system is never asked for: the owner has to turn it on in the settings. On PCs and tablets, Desktop, Documents and Download are three separate rights, and Download and Documents are open to every app to ask for.
- **What the user sees:** For the first kind only a line on the app's page, for the second a dialog, for the third a way into the settings. Android has the same idea for apps from outside of the store: 'Allow restricted settings' in the menu of the app's page.
- **Good:** It answers what the owner asked: 'prompt, or send the user to settings'. For Doma: asked are folders, internet, home network, camera, microphone, one window. Only in Control Panel are all files, reading keys, controlling other windows, recording at any time, and starting programs outside of the sandbox.
- **Bad:** Malware explains to people step by step how to flip the switch, so the page needs one plain sentence on what the app can do then. Too many questions of the second kind train people to click yes, so everything that a file dialog or a button can solve should not be a right at all.
- **Source:** <https://raw.githubusercontent.com/openharmony/docs/master/en/application-dev/security/AccessToken/app-permission-mgmt-overview.md> (read in the source)

## Lessons from other systems

- Don't ask at installation. In a study of Android's old lists, 17% of people paid attention to them, and 3% of those in the online survey could answer all three questions about them (https://www2.eecs.berkeley.edu/Pubs/TechRpts/2012/EECS-2012-26.html). Android 6 moved the questions to the moment of use. A few switches at installation, as GrapheneOS has for the network, are fine.
- One question at the first use isn't enough either. In a field study with 131 people, the first answer matched what they wanted later in about 84% of cases, so it was wrong about one time in six (https://arxiv.org/pdf/1703.02090). So answers need an end ('Only this time', unused apps), a report, and one place to change them.
- All or nothing was the big mistake of both phones. Apps refused to work without all contacts or all photos, and people gave in. Android and iOS then spent years adding partial answers and pickers: photos in iOS 14 and Android 14, contacts in Android 17. Start with the partial answer. The best right is one that nobody has to ask for, because a file dialog or a button does the job.
- Too many questions destroy the good ones. The paste question of iOS 16.0 came so often that Apple shipped a fix in 16.0.2 and added Ask, Deny and Allow for each app in 16.1 (https://macrumors.com/2022/10/17/ios-16-1-paste-from-other-apps-settings). Apple's own guide says that the automatic question about limited photos, once per app life cycle, isn't what most apps should use. If a key or a click already says what you want, take that as the answer.
- Don't let old apps escape the rules. Android ties many rules to the version that an app was made for, and malware claimed to be old to avoid the questions, so Android 15 refuses to install the oldest (https://developer.android.com/about/versions/15/behavior-changes-all). In Doma, X11 apps are that hole: same rules, an X server for each app, or a clear warning.
- Don't ship a wall with holes and call it a wall. GrapheneOS had planned rules for which apps may talk to each other, and in March 2026 refused a contributed version because it was 'known to be incomplete and trivially bypassed in many ways'. It will now probably add more nested profiles instead (https://github.com/GrapheneOS/os-issue-tracker/issues/2197). Doma's page should say what each switch does not stop.
- Accessibility is the master key. Whoever may read and press everything on screen needs no other right. Android first hid it behind restricted settings, and in 2026 limited it to real accessibility tools in Advanced Protection (https://thehackernews.com/2026/10/android-17-advanced-protection-locks.html). In Doma, reading other windows and sending keys belong only in Control Panel, never in a dialog. BlackBerry already had 'Keystroke Injection' as a right of its own.
- The question must be impossible to cover or to hit by accident. Android had to block clicks through foreign windows (Android 12), let apps hide overlays, and stop windows from the background (https://developer.android.com/privacy-and-security/risks/tapjacking). Doma's compositor can do it properly: the question is on top of everything, nothing can lie over it, sent keys don't reach it, and its buttons only work after a short moment (the last point is my suggestion).
- The safe answer has to be the easy one. A review of Symbian criticized that its question about the network had 'yes' on the key that people usually press (https://www.usenix.org/system/files/login/articles/73507-li.pdf). It also asked for a few plain sentences instead of technical capabilities, and noted that one right for each interface would have meant over 1000.
- A signature is not consent. On Symbian, the dangerous capabilities came from a paid certification and from the manufacturer, not from the owner, and developers hated it, as one of the people behind it writes (https://franklinheath.co.uk/2009/06/08/the-symbian-signed-story-part-3). Signatures are good for telling which app it is. The decision belongs to the owner.
- Exceptions for the terminal are a back door. macOS lets everything started from Terminal or over SSH into the local network without asking, and counts a helper program as part of the app that started it (https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy). The second is worth copying. The first means for Doma that no app in a sandbox may ever start or control Terminal without a question.
- Hold the app instead of refusing it while the question is open. iOS may refuse the first network attempt before anyone has answered, and tells developers to try again. Doma's plan with fanotify, where the app waits, is better. It needs a time limit and a plan for apps whose window freezes meanwhile.
- Taking a right back must work at once. Android ends the app when a right is revoked. On Linux, a file or connection that is already open stays open (my inference), so 'Don't allow any more' needs to restart the app, and Doma should say so.
- Not everything fits Doma. Apple's Stolen Device Protection demands a face or finger and an hour of waiting for critical changes (https://support.apple.com/en-us/120340), and Android's Advanced Protection can't be switched off in parts. Both go against 'the owner has the last word, no password prompts', so at most offer them as something that the owner turns on.
- What I know only from memory: iOS's words when one app opens another, the exact text of iOS's paste question, iOS 15.2 and iOS 16 as the first versions of the privacy report and of Lockdown Mode, and that Android grants the internet to every app without asking. For BlackBerry I read two pages of the manual of the 8100 (https://www.manualslib.com/manual/17553/Blackberry-8100.html?page=237): its firewall asked before an app sent or received data, and the question could be turned off and brought back.
