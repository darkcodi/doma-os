# Design

How Doma looks and handles, what its apps do and what they say. [Architecture](ARCHITECTURE.md) covers what happens underneath.

## The approved design

**The owner approved the design on 26 December 2026.** [`design/`](../design/README.md) has the rules for colors, edges, sizes, letters and icons. This page doesn't repeat them.

It has the spirit of an office PC of the year 2000: grey windows with a blue title, a bar at the bottom with a button for every window, one menu behind the **Start** button, and Explorer for files. A change to the look starts with real pictures of Doma to choose from, and goes into the code once the owner has chosen. In the code, the look is data in [`crates/look`](../crates/look).

**What a change to the design must keep:**

- **Everything is where you expect it.** Whoever has used an office PC finds the menu, the windows and the files without help.
- **What only Doma has sits where that PC had something of the same kind.** **Keep after restart** is an entry with a tick in a menu, and **Encrypt contents** is a check box in Properties. Nothing of it looks like an addition.
- **What is normal has no mark.** Only the exception has one. So a kept folder looks like any folder, and a temporary one has a small clock.
- **Every line is one pixel, and every pixel counts.** No round corners, no soft shadows, nothing blurred, and small letters without smoothing.
- **It is all of one piece.** An old theme on top of a modern desktop would be something else.
- **The icons, the logo and the words are Doma's own.** There is one look, and no dark mode.

The rest of this page says what the desktop and its apps do. The sketches show what is in a window. The sketches, the words on screen and the details of **Keep after restart** and **History** are [proposed](DECISIONS.md#filled-in-by-these-docs).

## How it should feel

- **Everyday changes are immediate.** An app is there as soon as it is downloaded. Drag a second monitor to the left of your laptop and the layout changes at once. Night light, wallpaper and volume respond without a system rebuild. The keys for the volume and the brightness show their slider for a moment, at the bottom of the display, and typing goes on meanwhile. [Other keys with a picture](#keys-with-a-picture) answer in the same way.
- **Scrolling follows the fingers.** What two fingers push on a touchpad goes on for a moment after they are lifted, slows down and stands. Whoever rests them before lifting them, clicks or puts them down again stops it at once. A wheel moves three lines with each notch, and nothing goes on after it.
- **Slow changes say where they stand.** Turning on a service needs a build. **Your changes** lists it as not active until you activate it.
- **Risky changes undo themselves.** If you don't confirm a new display layout in time, the previous one comes back.
- **Nothing disappears by surprise.** Explorer shows what won't survive a restart, before the restart.
- **Words are plain.** Apps are called **Doma Explorer**, **Control Panel** and **Software**. Nix vocabulary stays out of the interface.

## The look

Signing in, the lock screen, the taskbar and the apps share one design.

| Element | What makes it Doma |
| --- | --- |
| Logo | Three houses on one street: blue, yellow and red. *Дома* is Russian for "houses". Small, they have no windows |
| Windows | A raised grey frame and a title bar over the full width: blue in front, grey behind. Third-party apps get the same one |
| Taskbar | A bar at the bottom of each display with the Start button, small icons to start apps, a button for every window, and the tray with the clock |
| Desktop | The wallpaper Lake with a few icons: My Computer, Home, Projects, Trash. You can choose another picture, or plain blue |
| Firefox | As if it had been made for this desktop: tabs like those of a property sheet, Doma's icons in the bars and menus, a sunken address field, and its settings in grey. Web pages stay as they are. [Doma's look](ARCHITECTURE.md#third-party-apps) stays when you choose another theme or sign in to Sync |
| Controls | Compact, so a window shows its content and little else |
| Colors, fonts, edges and spacing | Data in one small file that comes with Doma. Changing it never needs a compiler |

```text
┌────────────────────────────────────────────────────────────────────┐
│ Home                                                         _ □ × │
├────────────────────────────────────────────────────────────────────┤
│ File  Edit  View  Tools  Help                                      │
│ < Back   >   ^  |  Search   Folders  |  Copy   Move   Delete       │
│ Address  /home/ana                                     [ Go ]      │
├──────────────────────────┬─────────────────────────────────────────┤
│ Home                     │ Builds (t)    Desktop       Documents   │
│                          │ Downloads     Music         Pictures    │
│ Scratch                  │ Projects      Renders (t)  >Scratch (t)<│
│ Folder, 7 items          │ Videos        shopping.txt (t)          │
│                          │                                         │
│ Temporary. It will be    │                                         │
│ erased at the next       │                                         │
│ restart.                 │                                         │
│ Keep after restart       │                                         │
├──────────────────────────┴─────────────────────────────────────────┤
│ 11 items (4 temporary)                      │  1.2 TB free         │
└────────────────────────────────────────────────────────────────────┘
 [Doma] | Home | Terminal | script.txt - Text Editor    (2) ...  14:05
```

In this sketch, `(t)` stands for the small clock on the icon of a temporary item.

## Windows

**Every window stands alone.** It has a title bar with its icon, its title and three buttons: minimize, maximize and close. Every edge and corner resizes it. A new window opens a little lower and further right than the last one. There are no groups of windows and no second desktop to lose one on. Two of them can share the screen, half and half.

- **Double-click the title** to maximize the window, and again to restore it. A double-click on its icon closes it.
- **Drag a maximized window by its title,** and it gets its size back below the pointer and comes along.
- **Drag a title to the left or right edge of a display** and a line shows half of that display. Let go, and the window has that half. Where two displays meet, the line stays on the side you came from even if the pointer goes a little past the edge. Keep dragging to take the window across. At the upper edge, the line goes around everything, and the window is maximized. The line looks like the one that a window was moved with in Windows 2000. `Esc` puts the window back.
- **A window on a half** is beside the taskbar and not under it, and keeps its frame. An app that needs more than that gets it, from the edge on. Drag an edge of the window, and it is a window like any other again. Drag its title, and it gets its size back below the pointer. **Restore** takes it back to where it was before, also after an update or when it opens the next time. If another window of the same app has that half already, a new one opens beside it.
- **Right-click the title,** or the button in the taskbar, for the window menu: **Restore**, **Move**, **Size**, **Minimize**, **Maximize** and **Close**. With more than one display, it also has **Move to the other display**.
- **A maximized window** fills everything above the taskbar and keeps its title bar. Only a full screen, such as a film, covers the taskbar too.
- **A minimized window** is in the taskbar and nowhere else.
- **A question or a property sheet** has only the button to close it, has no half of the screen, and stays in front of the window that it belongs to.
- **A menu, a list or a tooltip** is above all windows and the taskbar, also if it belongs to the desktop or to a window further back. Only a question of Doma and an app that fills the screen stay above what opens behind them.

| Keys | What they do |
| --- | --- |
| `Alt+Tab`, `Alt+Shift+Tab` | Go through the open windows, forward or back |
| `Alt+F4`, `Super+Q` | Close the window |
| `Alt+Space` | Open the window menu |
| `Alt` alone, `F10` | Open the first menu of the window, and go on with the arrow keys |
| `Super+Up`, `Super+Down` | Maximize, and restore or minimize. In full screen, the first does nothing and the second minimizes |
| `Super+Left`, `Super+Right` | Put the window onto the left or right half of the screen. The same key again takes it to the nearer half of the display on that side, and the other one back to where it was |
| `Super+Shift` with an arrow | Move the window to [the display on that side](#windows-on-several-displays) |
| `Super+D` | Show the desktop, and bring the windows back |
| `Super+P` | Choose [what several displays show](#several-displays) |
| `Super` | Open the Start menu |
| `Super+E` | Open Explorer |
| `Super+T` | Open a new window of Terminal |
| `Super+Pause` | Open System Properties |
| `Ctrl+Alt+Del` | Open [the box that helps](#ctrlaltdel) when nothing else does. Works also while an app has every other key |
| `Ctrl+Shift+Esc` | Open [Task Manager](#task-manager). Works also while an app has every other key |
| `Super+L` | Lock |
| `Super+Space` | Go to the next [keyboard layout](#the-keyboard), if there is more than one. In every app, and on the lock screen |
| `Print` or `Alt+Shift+3` | Take a picture of the screen, into Pictures. A click on the balloon that says so opens it in [Paint](#paint) |
| `Shift+Print` or `Alt+Shift+4` | Select an area of the screen in [Snipping Tool](#snipping-tool) |

Your own shortcuts come first, and Control Panel can turn off any of these.

Doma asks apps that draw their own title bar to hide it. An app that doesn't listen shows both.

### Windows on several displays

- **A window that is dragged stays with the pointer,** also between two displays with different scales and where their edges don't line up. The pointer goes over only where the other display begins. Let go behind the taskbar or in a corner where no display is, the title comes back into sight.
- **It has the scale of the display that shows most of it.** On the other one, its content is a little blurred until it is all on one side. Its title and its menus are sharp on both.
- **`Super+Shift` with an arrow** moves the window in front to the display on that side, to the same part of it and with the same part of its size. A maximized window and one in full screen fill the other display, one on a half gets the same half there, and a window that can't be resized keeps its size. Its dialogs come along. If nobody has touched it since, the way back leads exactly to where it was. Without a display on that side, nothing happens.
- **A new window** opens where that app was last. Without such a place, it opens on the display with the active window, or on the one with the pointer if no window is active. A dialog opens over its window.
- **What happens to windows when a display goes** is in [Architecture](ARCHITECTURE.md#displays-that-come-and-go).

### An app that doesn't answer

After a click or a key, Doma asks the app of that window for a sign of life. **If there is none within five seconds, the title says so: "Letter - Text Editor (Not responding)",** in the taskbar, too. If the app answers after all, the title is as before.

**Closing such a window leads to a question:** *Text Editor isn't responding. End it now?* **End now** ends the app at once, and what isn't saved there is lost. **Cancel** waits. The question goes away by itself if the app comes back. Nothing is ever ended without that question.

A frozen app stays connected, however long somebody moves the pointer over it. Doma holds back moves, clicks and keys that would only fill up its line.

Older apps, which come through the X server, never say so. What stands between them and Doma answers for them.

### A question about an app

When an app wants something of yours that you haven't decided about, it waits, and Doma asks. [App isolation](APP_ISOLATION.md#the-windows) has a picture of each question.

- **Everything behind it goes dark,** on every display, and nothing but the question gets keys and clicks. It stands in the middle of the display that you are using, and no app can cover it. An app that fills the screen could draw a picture of all this, but an answer there allows nothing. While a real question is open, the `Super` key does nothing.
- **It looks like a window of the app that asks,** with its icon and its name in the title. The bold sentence says what the app wants. The address, the path or the command stands below that, word for word. A very long one scrolls.
- **Everything that can be clicked is grey for 0.7 seconds,** the rows and boxes as well as the buttons. If somebody was typing or clicking when it came, it is grey until 1.5 seconds have passed without that. So a key or a click that was meant for something else is no answer.
- **`Return` takes the smallest yes,** such as **Only this file**. For a link it takes **Don't open**. `Esc` and the × close the window, and the app gets a no for this one time.

([Proposed](DECISIONS.md#app-isolation), but for the dark desktop, the smallest yes and the questions that the owner [chose](DECISIONS.md#the-product))

### A program that wants root

When a program wants to run something as root, a window asks first. What you type yourself in Terminal runs at once. [Security](SECURITY.md#becoming-root) says what counts as typed.

<img src="images/security-options/root-question.png" width="438" alt="The window Root: Claude Code wants to run systemctl restart tailscaled as root. Below are the folder and what has started it, the choices Once and Everything it starts, for 15 minutes, and the buttons Allow and Don't allow">

- **It works as [the question about an app](#a-question-about-an-app):** everything behind it goes dark, nothing covers it, and in the first moment nothing in it can be clicked.
- **The bold sentence names the program that is behind it,** such as Claude Code, a script or a build script of a project, and not the shell in between. **Started by** has the whole way.
- **The command stands there word for word.** If it isn't a program of the system, it has its whole path. If the program has set something that changes the command, a line **With** says it. For `systemctl` and others, **What for** says in words what comes of it.
- **Once** is chosen at the beginning. **Everything it starts, for 15 minutes** is for the program in the bold sentence, and ends early when that program ends.
- **If you have typed it yourself** and the window comes anyway, it says *Your shell wants to run this as root*, and a line **Why** has the reason: *~/.bashrc has changed since you signed in.* In place of the 15 minutes, you can choose **From now on, because I have changed it myself**. Terminal says the same in one line while it waits.
- **`Return` allows it,** `Esc` and the × don't. After 5 minutes the window closes by itself, and that is a no. It also closes when the program that asked is gone.
- **One question at a time.** The next one comes when this one is answered, and what the first answer allows isn't asked again. If more of them wait, the window says how many.
- **A key from Doma Keys, a project that starts something and a key in a commit** ask in a window of the same kind.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the line **Why**, and the choice that belongs to it)

### A program that wants a key

When a program such as Claude Code wants to use something from [Doma Keys](DOMA_KEYS.md#git-gh-and-ssh), the same kind of window asks.

<img src="images/key-question.png" width="438" alt="The window Key for GitHub: Claude Code wants to push to GitHub. Below are 3 commits to fix-tray in darkcodi/doma-os, the key PC, which stays here, and what has started it. The choices are Once, For 4 hours: fetch, push and sign commits at GitHub, and Always: the same, whenever Claude Code wants it. Small and gray below: Every program of yours can start Claude Code, and so use this key. You take it back in Doma Keys. The buttons are Allow and Don't allow">

- **Once** is chosen at the beginning. **For 4 hours** says what it covers: *fetch, push and sign commits at GitHub*, for `gh` *read, and work on issues, pull requests and releases*, and at another server *everything that deploy may do at shop.example*. What a program gets to see has **Everything it starts, for 4 hours** instead.
- **Always: the same, whenever Claude Code wants it** is only there for [a program that Doma knows for sure](DOMA_KEYS.md#always). What it costs stands right below it, small and gray. No second question comes, and no password. `Esc`, the x and no answer are a no.

- **The title and the bold sentence have only what is certain:** who asks, what for, and a server that has proven who it is. If nobody knows the server, the sentence says *a server*, the line **Server** says what the program calls it, and there is only **Once**.
- **What** is what the program says about it: which branch, how many commits, which command.
- **New** is there the first time that this key goes to this server.
- **Key** says which one it is, and whether it stays here or the program gets to see it.
- **After 100 seconds** it closes, because a server hangs up then. A balloon *Nobody answered* says what was wanted, and stays in the list of missed ones.

### An app that wants to open your files and links

When another app than now wants to open a kind of link or file, the same kind of window asks. Until you say yes, nothing changes.

<img src="images/default-app-question.png" width="438" alt="The window ChatGPT: ChatGPT wants to open web addresses. Now: Firefox. Then: ChatGPT. Below are a box Don't ask again for ChatGPT, which isn't ticked, and the buttons Use ChatGPT and Keep Firefox">

<img src="images/default-apps-question.png" width="438" alt="The window GIMP: GIMP wants to open 9 kinds of files and links. Each has a ticked box and says which app has it now, such as PNG pictures, now Picture Viewer, and Photoshop pictures, now no app. Below are a box Don't ask again for GIMP, which isn't ticked, and the buttons Use GIMP and Change nothing">

- **It comes when an app sets itself,** right after an installation for everything that the new app can open, and when a kind of link gets its first app, such as `claude://`.
- **It doesn't come** for Doma's own apps, for the apps that a new computer starts with, and when an update of an app can open more kinds of files.
- **One kind shows both apps,** and the button says which one stays. **Several kinds are one window** with a box for each, all of them ticked. You get what stays ticked when you click **Use**. A long list scrolls.
- **`Return`, `Esc` and the × change nothing.** The same installation doesn't ask again, but an app that sets itself once more does.
- **Don't ask again** counts for this app, with either button. What it opens then changes only if you choose it yourself, for example with **Open with**.
- **Several apps come one after the other,** and none while the screen is locked.

A yes is a line in [your profile](PROFILES.md#which-app-opens-a-file), as if you had chosen the app yourself. ([Proposed](DECISIONS.md#filled-in-by-these-docs): at most 200 kinds in one window. The others stay as they are, and a line says how many)

### A passkey

When a website wants a [passkey](DOMA_KEYS.md#passkeys) from Doma Keys, or wants to make one, this window opens in front of Firefox.

<img src="images/passkey.png" width="438" alt="The window Passkey: Make a passkey for shop.example? Below are the account sam and the buttons Make passkey, Use a security key and Cancel">

- **The bold sentence has the site,** as Firefox says it: *Sign in at shop.example?*, *Which passkey for shop.example?*, *Make a passkey for shop.example?* Only the name of the account comes from the page.
- **Several accounts** are a list, the last used one first. A double-click signs in.
- **It is an ordinary window,** so you can look at another one before you answer. In the first moment nothing in it can be clicked. `Return` is the first button, and `Esc` and the × are a no.
- **It closes by itself** when the page doesn't wait any more, and after 2 minutes.
- **While Doma Keys is locked,** it has **Unlock Doma Keys...** After that, it comes back with your accounts.

### A key in a push

When a `git push` or **Push** in [Your changes](#your-changes) would take [a key or a password](SECURITY.md#keys-in-a-push) along, it waits, and Doma asks.

<img src="images/security-options/key-in-a-commit.png" width="438" alt="A window before a push to GitHub: this commit has a key in it, in src/config.rs, line 12, on its way to a public repository. The buttons are Don't push, Show the line and Push anyway">

- **It looks like [a question about an app](#a-question-about-an-app):** in front of everything, with everything behind it dark, and its buttons grey for a moment.
- **`Return`, `Esc` and the × don't push.** Only **Push anyway** does, and then Doma doesn't ask about this key again.
- **Show the line** opens [Notepad](#notepad) at the line. If the key is only in the commit any more, Notepad shows the file as the commit has it. The question then becomes an ordinary window, so that it doesn't cover the text. It waits for the answer beside it.
- **Several keys are one window with a list.** **Show the line** shows the one that is chosen in it.
- **The key itself never shows,** only its first letters.
- When the push ends, for example with `Ctrl+C`, the window goes, too. After half an hour without an answer, nothing is pushed.

([Proposed](DECISIONS.md#filled-in-by-these-docs): the list, and the ordinary window after **Show the line**)

### A new project

When you clone or open a project of somebody else that starts programs by itself, one window says which. [Security](SECURITY.md#projects-of-somebody-else) says what it knows and what it can block.

![A window: shop starts programs by itself. When you run claude, git status or npm install, a script of the project starts, too. AGENTS.md has 41 characters that you can't see, and Doma always blocks what git status would start here. The buttons are Show the files, Allow for this project and Block all](images/security-options/project-starts-things.png)

- **On the left what you type, on the right what then starts, too,** word for word. For a folder inside of the project, it says `npm install in web`. More than 10 lines scroll.
- **Below that is what else you should know:** characters that you can't see, what Doma always blocks, and what it can't block.
- **Show the files** goes through the files one by one in the same window: those that name the programs, and the scripts themselves. Hidden characters are visible there, in square brackets. After the last file, **Back** leads to the list.
- **Allow for this project** and **Block all** count until the project brings something new. If you close the window, nothing is decided. It comes back when Claude Code, npm or pnpm is about to start something.
- **If you have answered before,** it says *shop starts something new by itself* and lists only that.
- **The terminal says the same as text,** also where no window can open, such as over SSH. `doma look --allow` and `--block` answer there, if you type them yourself. An agent can't.

### A login in Firefox

A click in a field to sign in with opens a list right below it, in the look of a drop-down. It is a window of Doma, so no page can cover or change it. How it works is in [Doma Keys](DOMA_KEYS.md#firefox).

- **The first line says for which site it is:** *For shop.example*, in soft letters. Compare it with what is in front of you. Below are your logins with a key, passkeys with a fingerprint, and after a line **New password…** and **Open Doma Keys**. A login of a site above has that in brackets: *sam (example.org)*.
- **The first row is marked,** and Enter takes it. The arrows go through the list, and the pointer marks what is below it. The field keeps the keyboard: whoever types on doesn't have to close anything.
- **Without room below the field,** the list is above it. With the key in the toolbar, it opens at the pointer.
- **In a field for a new password,** the list opens also if you have no login there, and **New password…** is its first row, above your accounts.
- **While Doma Keys is locked,** it has one row: **Unlock Doma Keys…** It opens the field for the password, and once that is right, the page is in front again.

**After a sign-in,** a balloon asks *Save this login?*, with **Save** and **Not for this site**: *sam at npmjs.com, in Doma Keys. Firefox fills it in next time.* If another password is there, it asks *Change this login?*, and **Replace…** opens a list at the pointer with one row, *Replace the password of sam*. If something can't be saved after the click, a balloon *Not saved* says what and why.

### Keys with a picture

Keys do what their picture shows, on a laptop as on any other keyboard. They work in an app that fills the screen and while a menu is open.

| Picture | What it does |
| --- | --- |
| Loudspeaker, crossed-out microphone, sun | Volume, microphone, brightness |
| Play, stop, back, forward | For the app that is playing, or the one that did last |
| Projector | Opens the list with [what several displays show](#several-displays) |
| Antenna or airplane | Turns the radios off and on. The kernel does that by itself, also before anybody has signed in, and Doma shows what has become of it |
| Gear | Opens Control Panel |
| Magnifier | Opens [Search](#search), or closes it |
| A row of windows | Shows all windows in the box of `Alt+Tab`. It stays until one is chosen with the arrow keys and `Return`, or with a click. The same key or `Esc` closes it |
| Tiles, for all apps | Opens the Start menu |
| Folder | Opens Explorer |
| Globe, note, calendar, calculator | Opens the app for it. If there is none, nothing happens |
| Envelope | Opens the mail app you chose, or [Mail](#mail) if you haven't chosen one |
| Padlock, camera or scissors | Locks, or takes a picture of the screen |
| Lit keyboard | The light of the keyboard. Where it has only one key, that goes from off to bright and round again |
| Touchpad | Turns the touchpad off and on, the same as in [Mouse Properties](#mouse-properties), so it stays like that |
| Moon | Sleep |
| House, star, arrows, copy and the like | For the app that has the keyboard |

**What you can't see is said for a moment,** in the same small window as the slider for the volume: **Microphone off**, **Wi-Fi off**, **Touchpad off**, or the light of the keyboard. On the lock screen, the keys work that open nothing and show nothing private. When you sign in, those for the brightness and the radios do.

The list of shortcuts in Control Panel has only keys without a picture. Any of the others can be added there, and then it does what you have chosen.

### The power button

**A press asks what the computer should do,** with the same question as **Shut down…** in the Start menu, in front of everything. It only counts once: a second press opens nothing more and answers nothing.

- **Something else** can be chosen in [Power Options](#power-options): sleep, lock, shut down or nothing.
- **At the sign-in and on the lock screen** there is a small question as well, with **Shut down**, **Restart** and **Cancel**. The lock screen doesn't say which files would be gone, or what is in the way if the computer has to stay on.
- **Where nobody can ask,** the press turns the computer off in an orderly way: while the passphrase of the disk is asked for, on a text console, and if the taskbar is missing.
- **A press that wakes the computer** does nothing else.
- **Holding the button** for some seconds cuts the power. The computer itself does that, and no program can save anything.

### Sharing a window or display

A red line runs around each shared window. A strip beside it says who sees it and has **Stop sharing**. It moves with the window, above it where there is room and below it otherwise. A hidden window keeps its named strip at the top. A shared display has the line along its edges and the strip at the top of that display. The screen sharing icon lists every session, also in full screen. Hiding it in [Tray Icons](#tray-icons) leaves the line and the strip in place.

When two apps see one window, each gets a row and its own button. When one app asked for two windows together, either button says **Stop sharing both**. Separate requests stay separate, even from the same app. [What an app sees of the screen](SECURITY.md#what-an-app-sees-of-the-screen) explains how this differs from sending one picture.

## The taskbar

**The Start button** opens the Start menu. It is that of Windows 2000, with large icons and "Doma OS" reading upwards on a band from black to blue: Software and Doma Update at the top, then **Programs** with all apps, **Documents** with the files used last, Control Panel, Search and System Properties, then **Lock** and **Shut down**. Whoever would rather type than look taps `Super` and types: the first letter turns the menu into [Search](#search).

**Programs has folders,** and each opens beside the one before, by pointing at it or with the arrow keys. Doma sorts the apps by itself:

- **System apps** has all of Doma's own but its games.
- **Accessories, Development, Games, Graphics, Internet, Office** and **Sound and video** have the others, by what they say about themselves. If there is only one app for a folder, it stands below the folders instead. **Games** is always there, because Minesweeper and Solitaire are in it.
- More than fit on the display are in parts by letter, such as **A – G**.

**Folders of your own.** Right-click an app there and choose **Move to**, then a folder, **Programs** for none, or **New folder…**. A folder can be in another one. **Let Doma decide** puts the app back where it was. A right-click on a folder of yours has **Rename…** and **Remove folder**, which keeps the apps. All of that is part of your [profile](PROFILES.md#the-start-menu).

**Quick Launch** is beside Start. **Show the desktop** stays first. Explorer, a browser and Terminal are pinned to begin with. Right-click an app in **Programs** or its window button and choose **Pin to taskbar**. Each app gets one shortcut. A click starts the app as it does in Programs.

Drag a shortcut to move it. A line shows where it will go. Its right-click menu has **Move left**, **Move right**, **Unpin from taskbar**, **Open in Explorer** and **Properties**. Unpinning keeps the app and all its windows. **»** shows the shortcuts that don't fit, with the same menu on a right-click. Every display uses the [same order](PROFILES.md#the-taskbar).

**Where an app is and what it may do** is at the end of a right-click on the app in the Start menu, on its shortcut and on its button. **Open in Explorer** shows its program in its folder, and isn't there if nobody knows where that is. **Properties** opens [the properties of the app](APP_ISOLATION.md#the-properties-of-an-app), and is in the menu of a window's title, too. Every app has them, also Doma's own, and so does a window that belongs to nothing in the Start menu.

**The buttons in the middle** are the open windows, in the order in which they were opened. A click brings a window to the front. A click on the one in front minimizes it. **A right-click where the bar is empty** has **Task Manager**, **Show the desktop**, [**Tray Icons…**](#tray-icons) and **Adjust date and time**.

**The tray** is the lower right corner: small signs and the time. A sign is there only while it has something to say or to set. One for a [printer](#printers) comes and goes with what is printed.

| Sign | A click opens |
| --- | --- |
| A page with a pencil and a number | [Your changes](#your-changes). The number is how many aren't committed |
| Steel hammer | Current and queued Rust builds, while **Build server** is on. **Open Build Monitor** leads to the [reports](#build-monitor) |
| Network | A menu with the [networks](#networks), to change over to another one. For Wi-Fi it is a dot, and the better the signal, the more waves are above it: none to three. All of it is grey while Wi-Fi is off, and only the waves while it connects. A red cross says that there is no connection, and a red mark that the connection doesn't lead to the internet |
| Bluetooth | A menu with the devices, to change over to another one |
| Nine beads in three rows, four dark and five pale | [Tailscale](#tailscale), while it is on: whether this computer is connected, the devices that are online, and the exit node. A green arrow on it says that everything goes to the internet through another device, and a red mark that something is wrong |
| Volume | A small panel with the slider, the loudspeakers and the microphones to choose from, and the ways to **Volume Control…** and **Sounds and Multimedia…**. Nothing listens to the microphone there, and without one there is nothing about it. The speaker has one, two or three waves, one for each third, and a red cross while it is silent |
| Sun or moon | A small panel with the brightness and the night light. It is a moon while the night light is on. On a screen with a backlight that Doma controls, the slider sets the brightness. The brighter the screen, the more and longer rays the sun has, and the fuller the moon is, in three steps. Without a backlight that Doma controls, the panel has only **Night light** and **Display settings…**. The sign keeps its color and uses the middle step. |
| Battery | A panel with what is left and for how long, each battery by itself, the three [power modes](#power-options) with a mark at the one in force, [**Stay awake**](#stay-awake) and **Power Options…**. The sign is green, yellow, and red from 10% on. A flash says that it charges, and a plug that it is plugged in and doesn't. Only on a computer with a battery |
| Cup of coffee | A menu for [Stay awake](#stay-awake): for how long, and **Allow sleep**. It is there on every computer, grey while that is off, and says until when |
| Bell | Notification Center, even when the list is empty |
| Two letters, white on navy blue | A menu with the [keyboard layouts](#the-keyboard), and a choice counts at once. It is the first sign, and only there with more than one layout |
| Signs of third-party apps | Whatever the app has there |

**Telegram Desktop** shortens numbers in the hundreds on its icon. Doma takes the full unread count from Telegram’s tooltip and draws it at the lower right of the paper plane. If Doma cannot tell the count from the tooltip, it shows Telegram’s own icon.

The badge is grey for **0** and when Telegram’s tray icon shows that all unread messages are in muted chats. It stays red if any unread message is in an unmuted chat or Doma cannot tell from the icon. Doma never needs to read the chats.

**Click the clock** to see the current month with today marked. The arrows on either side of the month and year move one month at a time, including across New Year. Click today's date below the calendar to go back to the current month. Opening the calendar again also starts there. Browsing leaves the computer's date and time alone.

**Adjust date and time** opens that page of [Control Panel](#control-panel). It is below the calendar and also on a right-click on the clock.

**Pointing at the sign for Your changes** also says what is under way, such as *Getting Blender ready* or *Building Steam*.

**Balloons.** A notification, of Doma or of any other app, is a pale yellow balloon above the tray. There is one at a time, and the next one follows. That there are changes to commit is said once, and then the number in the tray is enough.

A balloon from another app starts with the app’s name and its icon if Doma knows it. For a message from Marina in Telegram, the first line shows the paper plane and **Telegram**. Marina’s picture and name go below, above her message. For an app in a room, Doma uses the room to identify the app. The app can supply a picture for the message, but it cannot choose another app’s name or icon for the first line.

**Notification Center.** By default the bell stays beside the clock on every display. With nothing unread it is silver with a grey badge showing **0**. Otherwise it is gold with a red badge. Like Telegram’s, the badge shows the full unread count at the lower right, even above 99.

The list includes the balloon on screen, those still to come and the last 100 notifications, newest first. Scroll for older messages. Unread titles are bold. Opening or closing the list leaves them alone.

Click a message to mark it as read. A navy border goes around it, and its full text and any buttons appear. **Open** keeps the message in the list. A button that needs an app to answer goes away when the app can no longer answer. An app can take a notification back or ask for it to last only as long as the balloon.

The **×** in the top right of each message dismisses it in one click. **Mark all as read** keeps the messages. **Dismiss all** removes them.

### Tray Icons

Right-click an empty spot on the taskbar and choose **Tray Icons…**, or open **Tray Icons** from [Control Panel](#control-panel) or Search. You can get back here even if you hide every icon. The clock and date stay.

The list includes the icons of apps you run and every sign of Doma, even the ones that only appear sometimes. You can decide where the printer goes before you print anything. An app you moved or hid stays on the list when you close it.

- **In the tray** is the default. The icon appears beside the clock whenever it is in use.
- **Behind the arrow** puts the icon in a small panel above the tray. Click the arrow to see it. The same clicks, menus, wheel and counts work there. The arrow goes away when there is nothing behind it.
- **Hidden** takes the icon out of both places. The app or service keeps running and notifications still arrive.

**OK** saves your choices in the [profile](PROFILES.md#the-taskbar) and applies them on every display. **Cancel** leaves the tray as it was. To bring everything back, choose **Restore Defaults** and then **OK**.

## Search

Tap `Super` and type, or choose **Search** in the Start menu. Search finds:

- apps, whether they are running or not
- open windows
- commands in the menus of the app in front
- settings, which open at the right place
- files and folders
- entries of [Doma Keys](#doma-keys) by their names, which then open there. Search never has what is secret, and which one you chose isn't written down
- the result of a sum

An app that isn't installed is never among them, also not if nothing else fits: [Doma suggests no app](DECISIONS.md#settled). Software is an app like any other, and *install* finds it.

Search opens in the corner where the Start menu was. The best match is large and at the top, and the others follow in groups. `Return` opens it, or copies the result of a sum. `Esc` or a click elsewhere puts Search away.

## The apps

An app has the menus **File**, **Edit**, **View**, **Tools** and **Help**, as far as they make sense for it. **Help** has **About Doma**, which opens [System Properties](#system-properties). What you need often is in a tool bar as well, and a status bar at the bottom says the rest.

### Explorer

**Doma Explorer** is its whole name, in the Start menu, in Search and wherever programs are listed. In a sentence, Explorer is enough. It shows your folders in one window, and a double-click opens a folder in the same one. **Back**, **Forward** and **Up** lead through them, and the address says where you are. The house beside **Up** takes you to your home folder, as does `Alt+Home`. **Back** takes you back to where you were. **Open in new window** is there for when you need two, and so is the middle button of the mouse on a folder, in the tree and on the desktop as well. The buttons at the side of a mouse go back and forward, here and in Control Panel. Not in History, where Back changes the whole desktop. The view is thumbnails, large icons, small icons, a list or details. At the left is text about what you selected, or the tree of all folders.

At sign-in, Explorer draws the desktop. It opens a folder only if asked, for instance by a startup entry in your profile. If Explorer starts again during the same session, your open folders come back.

**Pictures show themselves.** In thumbnails, each is up to 96 pixels wide or high in a thin frame, as in Windows XP, and folders and other files have their icon in the same frame. Large icons show small pictures, too. Select a picture, and the pane at the left shows it larger. The folder Pictures and the folders in it open as thumbnails until you choose another view there, and any other folder opens with large icons.

**My Computer** has the disks of this computer and the drives that are plugged in. Below the name of each is a bar with how much of it is used, and "119 GB used, 392 GB free". The bar is red when less than a tenth is free. **View** changes between tiles and details, which have the same in columns. The pane at the left says what the selected one is, who made it and what is on it. Home and the Trash aren't in there: they are on the desktop, and beside My Computer in the tree.

- **Local Disk** is the one with Doma on it, with the houses on its icon. It is there once, however many folders are mounted from it, and also if it is encrypted. A double-click opens `/`. The pane there says that these folders belong to the system and are made anew at each start, and leads to Home. A Doma that runs from a USB drive has no Local Disk, because its `/` is in memory.
- **Other disks in the computer** are there, too: a second disk, or Windows beside Doma. Each part with files is an item of its own, and the pane says which ones share a disk. What a computer only needs to start or to repair itself doesn't show. Without a name, a disk goes by its size, and the part with Windows is called Windows. Nobody has to eject them, and they aren't on the desktop.
- **A drive that nobody has opened** says how large it is. Doma opens nothing only to find out how full it is. One with a password has a padlock.
- **Properties** has the pie, and for Local Disk **Make Room…**, which opens Storage in Control Panel.
- The numbers are read when the window opens, when somebody comes back to it, and when a drive or the files change through Explorer. They count as the makers of disks do, so 512 GB are 512 GB.

**Kept or temporary.** Everything that Doma erases at the next restart has a small clock on its icon. Everything else is kept and has no clock. All of it stands in one list, in one order. Text says the same: at the left about what you selected, in the status bar as a number, and in the details as **Kept** or **Erased**, below **After restart**.

**Create shortcut** puts a link beside each selected file or folder and selects the new links. For example, **Drawings** gets **Drawings - Shortcut**, and **Notes.txt** gets **Notes - Shortcut.txt**. If that name is taken, the next one is **Notes - Shortcut 2.txt**. Cut the shortcuts and paste them on the desktop or in another folder. If the folder is read-only, Explorer offers **Create on desktop** or **Cancel**.

A shortcut opens the original at its full path. Moving or deleting the shortcut leaves the original alone. A shortcut stays after restart in a kept folder, such as Desktop. An individual file rule cannot keep it. Including a shortcut in the repository saves only the link, including the full path to the original. If the original moves or is on a drive that is unplugged, the shortcut stops working until the original is at that path again.

**Links.** The icon of a link has a small arrow, at the lower left or, if the clock is there, at the lower right. If what it leads to isn't there, its name is pale in a window, and opening it says so and offers to delete the link.

| State | Meaning | Value in tests |
| --- | --- | --- |
| Temporary | Gone after the next restart | `temporary` |
| Kept | Has its own rule in the profile | `persistent` |
| Kept with Projects | A parent folder, here Projects, has the rule | `inherited` |

For a single file, choose **Keep after restart**. The file stays where it is and gets the same tick as a kept folder. Its [rule](PROFILES.md#individual-files) follows it through moves and renames in Explorer.

To keep a folder:

1. Right-click it and choose **Keep after restart**. The same is in the menu **File**, in Properties and at the left of the window.
2. Doma copies the existing files into persistent storage and verifies them. The folder shows its progress. When a program still has files open, the bar waits at 99%, and under it the pane says "Waiting for the following processes to close their files:", with a row for each process: its name and PID, such as "cargo (38219)". Doma goes on by itself once they are closed.
3. Doma switches over to the verified copy. The clock disappears, and the entry in the menu has a tick.
4. The tray counts one new change: the rule. The files themselves never go into Git.

A folder that is already kept with its parent doesn't get a second rule. Its tick is grey. To stop keeping a folder, take the tick away. That removes the rule, and Doma says when the files will go: the folder stays until the next restart, and is temporary from then on.

**In your repository.** Nothing in your home folder is in your repository until you put it there. Right-click a file or folder for two more ticks:

- **Include in repository** adds it to your private repository. It is there again after a new installation.
- **Encrypted** makes sure that nobody else can read it, not even the Git host.

In **Large Icons**, the Git sign at the lower right beside a file or folder means **Included**. A lock above it means **Also encrypted**. The pane at the left explains the signs. Thumbnails show the same pair beside the frame. In small icons, the list and the details, the signs stand side by side. Names keep their usual color. The signs follow the closest rule, including one on a parent folder. Commit and push are separate steps.

If a file looks like it holds keys or passwords, Doma suggests encrypting it. In the details, the column **Repository** says **Included** or **Encrypted** next to such files. [Profiles](PROFILES.md#files-in-your-repository) says more, and has the commands for a terminal.

You have the last word, even about your SSH keys.

**The address helps.** While you type, a list below shows the folders that fit: `~/Pro` has `~/Projects`. `Tab` takes the first one and shows what is in it, the arrow keys choose, and `Return` goes there. `Esc` closes the list, and a second one brings the old address back. Hidden folders show once you type their dot. A web address opens in the browser. The address of Control Panel does the same with its pages.

**Names.** `F2` changes the name of a file, and its ending stays. `Tab` goes on to the name of the next file, and `Shift+Tab` to the one before. If several files are selected, the first one gets the field, and all of them its name with a number, in the order in which they show: `Harbor (1).jpg`, `Harbor (2).png`. Names that other files have are left out, so nothing is ever replaced, and one **Undo** takes all of it back.

**New text file** is beside **New folder**, and its name can be typed at once.

**Columns.** In the details, a right-click on the names of the columns says which of them show. All but the name can go, and **Items** and **Created** are there besides the usual ones. That counts for every window, as their widths do.

**Search** looks for names, in the folder and in everything below it. **Open its folder**, in the menu of what it found, shows the file in its folder, in a window beside the search. The Search of the Start menu has the same.

**Deleting** puts files into the Trash. `Shift+Delete` erases them for good, after a question that says how many they are. It never goes on to another drive that is open in the folder.

**Undo** takes back the last step: a new name, a move, a copy, a new folder, or what went to the Trash or came out of it. What was replaced comes back from the Trash. Some steps can't be taken back, such as merging two folders. The menu says so then, as in **Can't undo merging**, and never offers the step before, which was about something else.

**Open with.** A double-click opens a file with the usual app. The menu of a file has **Open with** for another one: the apps that say they can open it, with the usual one first and bold, and **Choose another app…** for all others. That opens a small window as in Windows 2000, with a list of the programs and the tick **Always use this program to open these files**. Properties say which app it is, with **Change…** beside it. All of it works for several files, too, and **Always** for files of one kind.

A 3MF file shows the full icon of the app that opens it, or the 3D model icon if the app has no icon or is missing. **Always** for a 3MF file leaves ZIP archives alone.

A choice for always is part of your [profile](PROFILES.md#which-app-opens-a-file), and other programs, such as Firefox, do the same. [Default Programs](#default-programs) in Control Panel has all of them. Without a choice, a file opens with [the app that Doma remembers](#an-app-that-wants-to-open-your-files-and-links) for it. At first, that is Notepad for texts, the Picture Viewer for the pictures that it knows, and the first app that says it can for everything else. If there is none, Explorer says so and names no app.

**Archives.** **Extract here** makes a folder beside the archive, with its name. If there is just one folder or file in the archive, that is all you get, without a second folder around it. **Extract to…** asks for another place. **Compress** makes a ZIP of what is selected, and its name can be typed at once. All three show how far they are, can be stopped, and Undo takes them back. Explorer extracts ZIP, 7z, tar, and what gzip, xz, zstd and bzip2 have packed, and asks for a password where there is one. RAR is the format of one company. Explorer doesn't know it, says so and leads to Software.

A double-click on an archive does the same as **Extract here**, unless an app is there that opens archives. The first time, Explorer asks. An archive is never shown as if it were a folder.

**A downloaded app,** an AppImage, a `.deb` or a `.rpm`, opens with a double-click: [a wizard](#install-an-app) installs it.

Archives can come from anybody. So nothing is written outside of the new folder and nothing is replaced. What would lead outside, devices and names that no file can have are left out, and a message names them. An archive that would fill the disk ends before that. [Security](SECURITY.md#archives) says more.

**Send to.** If this computer is connected to [Tailscale](#tailscale), the menu of a file has **Send to** with your other devices that are online. Several files can go at once, with the same progress as copying. Tailscale only sends files, so for a folder the menu says that. If something didn't arrive, a message says what and why.

Files from your other devices land in Downloads. A balloon says so, and a click on it shows the file. Nothing there is ever replaced: the second `notes.txt` is called `notes 2.txt`. Tailscale doesn't tell which device a file came from, so Doma can't say it either.

**Properties** has all of it on one sheet, with a line below each check box that says what it does. For a folder, the tab **Apps** says [which apps can reach it](APP_ISOLATION.md#the-properties-of-a-folder), and can close it to all of them, and the tab **Protected** says [which programs may open what is in it](#protected-files). The last tab, **Earlier versions**, lists the versions of an included file, each with its date, its computer and the message of its commit. You can look at one, copy it or put it back.

```text
┌────────────────────────────────────────────────┐
│ Scratch Properties                           × │
├────────────────────────────────────────────────┤
│ / General \ Apps \ Earlier versions \          │
│                                                │
│ Type:         Folder                           │
│ Location:     /home/ana                        │
│ Contains:     126 files, 1 folder              │
│                                                │
│ Attributes:   [ ] Keep after restart           │
│               [ ] Include in repository        │
│               [ ] Encrypt contents             │
│                                                │
│               [ OK ]  [ Cancel ]  [ Apply ]    │
└────────────────────────────────────────────────┘
```

**Cleared away.** Forgot to keep something? Temporary files from earlier starts stay on the disk for 7 days, unless you change that in Control Panel. **Cleared away** in the menu **Tools** lists them. There you can bring them back or erase them now.

### Control Panel

[Control Panel](images/builds/control-panel.png) opens in **Classic View**. All the large icons share one window, under six headings. It opens wide enough for seven icons beside each other, so each heading has one row. Once you have had it open, it opens where and as large as you left it.

- **Display, sound and input** has Display Properties, Keyboard Properties, Mouse Properties, Shortcuts, Sounds and Multimedia, and [Tray Icons](#tray-icons).
- **Devices and connections** has Bluetooth, Device Manager, Printers, Tailscale and Wi-Fi.
- **Date, region and accounts** has Date and time, Regional Options and Users and Passwords.
- **Software and changes** has App Permissions, Default Programs, Doma Update, Git, History, Software and Your changes.
- **System and maintenance** has Build server, Event Viewer, Power Options, Services, Storage and System Properties.
- **Security** has Security Settings, Protected files, Doma Keys, Keys in your files, Known holes and Starts by Itself.

A click describes an item at the left. A double-click opens it. The headings stay with the icons as you scroll. **Views** also offers **Small icons**, **List** and **Details**, each in alphabetical order. Control Panel remembers the view.

- **Each page has a window of its own,** like the properties of a file: as large as it needs to be, and with tabs if there is much on it. Several can be open at once. The tray and Search open only the page, without Control Panel.
- **Most changes take effect at once.** Those pages have only **Close**. The properties of an app have **OK** and **Apply**, as those of a file do. **Tray Icons** has **OK** and **Cancel**. `Esc` closes the window too, unless there is something typed that it can take back. At the lower left, the window says how many changes aren't committed, and leads to them.
- **What is an app of its own** and still belongs here has an icon, too. Software, Doma Update, History, Your changes, System Properties, Device Manager, Event Viewer, Doma Keys, Keys in your files, Known holes, Printers and Services open directly. **Build server** opens the settings of Build Monitor.
- **Search** in the tool bar finds pages and places on them, also by the names that they had in Windows XP. *Add or remove programs* finds Software.

| Page | What you set |
| --- | --- |
| Wi-Fi, Bluetooth | [Networks](#networks) and devices, and whether a password is included in your repository, where it is always encrypted. Whatever you turn off stays off until you turn it on again, also after a restart |
| App Permissions | [What each app may reach](APP_ISOLATION.md#app-permissions-in-control-panel), sorted by what it is about, with a search. The camera and the microphone can be turned off for all apps |
| Default Programs | [Which app opens](#default-programs) web addresses, e-mail, pictures and every other kind of file and link |
| Security Settings | [What Doma asks about, looks for and puts away](#security-settings), with a box for each |
| Starts by Itself | [What was put away](#starts-by-itself) at the start of the computer, and what may start |
| Tailscale | The [private network](#tailscale) of your devices: signing in, its devices, and the way to the internet through one of them |
| Build server | Let your other computers build Rust projects here, or [choose another computer](DEVELOPMENT.md#building-rust-on-another-computer) by its IP address |
| Display Properties | One window with the tabs **Background**, **Screen saver**, **Night light** and **Settings**, as in Windows 2000. Screen saver has what shows when nobody is there, when it comes and when the password is needed, and [a line of time](#when-nobody-is-there) says what happens when. Search finds each tab also as Appearance, Lock screen and Displays |
| Power Options | [What the computer does](#power-options) by itself, with its lid and its buttons, and when the battery runs out |
| Sounds and Multimedia | [What Doma plays when something happens](#sounds), and [which loudspeaker plays and which microphone listens](#sounds-and-multimedia), how loud each is, and the sound devices. Volume Control has a column for each app |
| Mouse Properties | [What the buttons, the touchpad and the TrackPoint do](#mouse-properties), and how fast the pointer is |
| Date and time | The time zone, by the name of a city, a country or an abbreviation such as PST. Whether the time comes from the internet, which is on at first. When it is off, you set the date and the time yourself |
| Keyboard Properties | [How the keys behave](#the-keyboard): how held ones repeat, the layouts and what goes to the next one, and what Caps Lock does |
| Regional Options | The language of the apps, and how numbers, times and dates look: as in the language, or as in another country. Samples show what that means. Both need an activation, and the window says so |
| Shortcuts | Which keys open or do what |
| Storage | What fills the disk, and what is gone after the next restart although you may miss it: caches aren't in this list. **Keep after restart** and **Don't warn again** are below it. How long earlier versions stay, and how long temporary files of earlier starts stay. Both start at 7 days |
| Git | The address of your repository, the SSH key that opens it and the author of new commits. **Change…** saves a new name and email for future commits in this profile repository on this computer. The page says that the repository has to be private, because everything is in it. Doma creates a key, and you can choose another. If strangers can read the repository, Doma warns you before the first push |
| Users and Passwords | [Your name, your picture and your password](#users-and-passwords), and the [recovery key](SECURITY.md#secrets) for your saved passwords and encrypted files |

@ and starts a countdown. Without a confirmation, the previous layout returns, so a layout you can't see is never a trap.

#### Several displays

`Super+P` opens a list in the middle of the display with the taskbar: the four ways to use the displays that are plugged in, each with a drawing and a line that says what happens to which one.

```text
+-----------------------------------------------+
| [o][ ]  Laptop only                           |
|         Dell U2720Q goes dark                 |
| [o][o]  Duplicate                             |
|         The same picture on both screens      |
| [o  o]  Extend                                |
|         One large desktop across both screens |
| [ ][o]  Second screen only                    |
|         Only Dell U2720Q. The laptop goes dark|
|    P Next   Return Take it   Esc Leave it ... |
+-----------------------------------------------+
```

- **It opens on what is set now.** While `Super` is held, each further `P` goes to the next one, and letting go takes it. After a single press, letting go changes nothing, and the list stays, as on Windows. The arrow keys, `Return` and a click work as well, and `Esc` or a click elsewhere leaves everything as it is.
- **The key with a projector** opens it, too. Nobody can hold that one, so the list stays until one is chosen, and each further press goes to the next one. The key of many laptops sends `Super+P` and lets go at once, which comes to the same. A shortcut of your own with `do = "project"` works like `Super+P` if something is held with it, and like this key otherwise.
- **Each display shows its number** large in its upper right corner while the list is open, because two monitors of the same kind can't be told apart otherwise. Two that show the same have `1 | 2`.
- **With a single display,** the first one is chosen, the others are pale and say *Plug in a second screen first*.
- **A display that goes dark needs a yes.** Doma then asks *Keep this layout?* on a display that shows something, and goes back by itself after 15 seconds, or at once if a display comes or goes or a lid closes meanwhile. The compositor counts, so that it goes back also if the taskbar is gone. After Duplicate and Extend it doesn't ask.
- **Behind the lock screen, `Super+P` and the key do nothing.** What shows then is the lock screen, on every display that is on.

**No word assumes a laptop.** Only with a screen that is built in, and only while its lid is open, there is a "laptop". Everywhere else the words have the numbers of Display Properties, where 1 is the display with the taskbar. `crates/desktop/src/several.rs` has all of them.

| | On a laptop | On any other computer, and with the lid closed |
| --- | --- | --- |
| Two displays | **Laptop only**, **Duplicate**, **Extend**, **Second screen only** | **Screen 1 only**, **Duplicate**, **Extend**, **Screen 2 only** |
| More | The last one is **All but the laptop** | The last one is **All but screen 1** |

**Display Properties has the same four** on the tab Settings, in the list *With two screens* below the drawing of the displays. It counts at once, with the same question, and follows when `Super+P` changes it. With Duplicate, the drawing has both as one, `1 | 2`, and the resolution and the scale are those of both. With three or more it is called *With several screens*, and with a single display it isn't there. The screen that is built in is called *Laptop*, and isn't in the drawing while its lid is closed.

Select a display and check **Use this screen as the main screen**. The drawing marks it **(Main)**. Choose another one the same way. Main gets the password at sign-in and when unlocking the session. If it is off, unplugged or behind a closed lid, another display takes over until Main returns. The other displays stay covered. Each extended display has the full taskbar with Start, shortcuts, every open window and the tray.

What each of them does:

| | With two displays | With more |
| --- | --- | --- |
| **Only the first** | Screen 1. On a laptop, that is its own | The same |
| **Duplicate** | Both show the same | All show the same |
| **Extend** | Each one is a part of one large desktop. It is like this at first | The same |
| **Only the second** | The other one | All but the first |

- **It belongs to the displays that are plugged in together,** and comes back with them: the projector at work shows the same as the laptop, and the display at home is a second one.
- **Nobody is left in the dark.** If the only display that is on is unplugged, the other one goes on by itself. If the second one doesn't work, the first one stays on.
- **A display that somebody has turned off in Display Properties stays off,** as long as enough others are left.
- **Duplicate has the size and the scale of Main when it is on, otherwise of the first display.** Another one that can show just as many pixels does, and is as sharp. Otherwise the picture is made larger or smaller, as a whole and with the pointer, and black is where the shape is different.
- **What shows on two displays is there once.** There is one taskbar and one lock screen, and a picture of the screen or a call has it once.
- **With the lid closed, the other displays go on,** also as the only one of two that showed the same. That counts for one that was off, too, such as with **Only the first**: nobody can see the panel, and nobody is left in the dark. Two or more displays beside a closed laptop have a choice of their own, which begins with what was chosen before.

#### Users and Passwords

The window has the name and the parts of the one in Windows 2000. That one had a list of all users. A Doma computer has one person, so your name and your picture stand in its place, and the account and what it may do. The name of the account can't change, because the home folder and much more hang on it.

- **Your name** counts as soon as the keyboard leaves the field: at once at the sign-in and on the lock screen, and everywhere else after the next activation.
- **Your picture** is one of twelve that are drawn for Doma. The profile has its name, such as `picture = "sailing-boat"`. It stands beside your name at the sign-in and on the lock screen. Who has chosen none sees none there.
- **A photo of your own** can stand there instead. **Browse…** in **Choose a Picture** opens the window with the files. The one that is selected shows beside the list as it will be: Doma uses the middle of the photo. **Choose** is the last click. If a file can't be used, the window says why below the list and stays.
- **Choosing one of the drawings,** also the one from before, takes the photo out of the profile. As long as there is a photo, a line below the drawings says that, and that earlier versions in your repository still have it. [Profiles](PROFILES.md#a-photo-of-your-own) says what is stored.
- **Change Password…** opens a dialog with **OK** and **Cancel**, the only one in Control Panel: half a password can't count at once. It asks for the old one and twice for the new one, shows the keyboard layout and Caps Lock, and says how good the new one is. That is only a hint, and a weak one is allowed. What you type shows only while the tick is set at **Show what I type**. The old one and the new one can be pasted, and nothing can be copied. The new one has to be typed the second time, because nothing can be pasted at the sign-in.
- **At every moment, one of the two passwords works,** and [Security](SECURITY.md#a-new-password) says how. The dialog says when both have to be remembered, and that the change is done only when the new one signs you in and is stored for the next start. If a step fails, it says which password counts now.
- **Recovery key** says when the [key](SECURITY.md#secrets) is set up and shows its public ID in three groups of four. **Replace Recovery Key…** shows the same ID again, with a warning to keep the old words for earlier versions. **Cancel** is selected. Once the words open [Doma Keys](#doma-keys), too, the button leads to **The 24 words** there. On a new installation, **Use Recovery Key…** lets you type in the words instead.

The passphrase of the disk is another secret and stays as it is. Starting without a password isn't there yet. The box of `Ctrl+Alt+Del` has no **Change Password…**: it is for when something is stuck.

#### When nobody is there

The tab **Screen saver** is the one of Windows 2000, with a small monitor that shows the choice, **Settings...** for photos, **Preview** on the whole screen and **Lock now**. **A line of time** is new: a strip for *Plugged in* and one for *On battery* show what is on the display from now on, and a key marks from when on the password is needed. If the displays switch off before the screen saver comes, the screen saver is missing there, and you see why. Nothing is forbidden. A computer without a battery has one strip and no word about batteries.

**The password never comes before the screen saver.** A longer **Wait** moves it along, and an earlier password moves **Wait** along. One field counts for plugged in and on battery. If the profile has turned the password off for one of the two, the key's line isn't on that strip, and a sentence below says it.

At first the street at night shows, **Doma at night**. In the list are also a village, a lighthouse, your own photos, plain blue and none. The first movement takes the screen saver away. After 5 minutes it comes, after 10 the password is needed, and the displays switch off after 15, or after 10 on battery.

- **The street at night:** everybody is at home except you. The clock on the town hall is right. Once a minute a window lights up or goes dark, and in the small hours hardly any is lit.
- **When you come back, the lights go on** in the three houses of the logo: the lamp over the door with the first key, then two windows with each letter. After four letters all eight are lit and nothing more happens, so nobody across the room learns how long a password is. After a wrong password all of them are dark. The village and the lighthouse do the same.
- **The village** has the light of the real hour. When the sun rises and sets comes from the time zone and the date. Where it is cold, snow lies from December to February, and in the south from June to August. The calendar says so and not the weather.
- **The lighthouse** turns its beam once in an hour, by one step each minute.
- **Photos** fill the display. The next one comes after the time you have chosen. One that is gone or broken is passed over, and if none is left, the display is plain blue.
- **The time and the day** are in a quiet corner, large enough to read from a chair. They go away where the dialog is, because that has them.
- **Nothing burns in.** The picture and the time move aside by one pixel each minute, for an hour, and then back.

**Without a password, sleep doesn't lock either.** Whoever turns the password off isn't asked for it after opening the lid. `Super+L`, **Lock** in the Start menu and **Lock now** still lock, because somebody has asked for that.

#### Mouse Properties

The property sheet of Windows 2000, with a tab for the touchpad and one for the TrackPoint. Each of the two is only there while the computer has one, and comes and goes at once when something is plugged in or out. So a ThinkPad has **Buttons**, **Pointers**, **Motion**, **Touchpad**, **TrackPoint** and **Hardware**, and a PC with a mouse has four of them.

- **Buttons.** Right- or left-handed, with a drawing whose blue button is the one that chooses. That counts for the buttons of the touchpad and the TrackPoint, too, and not for taps. One click or a double-click opens files and folders, in Explorer and on the desktop. With one click, pointing at an item for a moment selects it, `Ctrl` and `Shift` still select more, and a second click does nothing, for whoever is used to two. Last, the speed of a double-click: a double-click on the houses switches their lights on or off. **The last two count in Doma's own windows,** also for the titles of all windows. Other apps have their own, and the window says so.
- **Pointers.** Normal, large or very large, and below that all pointers that Doma has, as they are then. The one that is chosen in the list is also in the box beside the sizes. A large one has each pixel of the drawing twice and a very large one three times, or as often as the scale of the display makes of that, but only whole times: the lines stay sharp, and on a second display with another scale the pointer is about as large. Last, **Show where the pointer is when I press Ctrl twice.** It is off at first.
- **Motion.** The speed of the mouse, acceleration, and which way the wheel goes.
- **Touchpad.** Use it at all, off while a mouse is plugged in, ignore it while somebody types, its speed, whether a tap is a click, where the right button is, and which way two fingers scroll. **A TrackPoint is no mouse,** so it never turns the touchpad off. Whoever presses the key of the touchpad while a mouse is plugged in gets it anyway, until that mouse is gone. With **Off while a mouse is plugged in**, the touchpad goes off when the mouse first moves or clicks, because many keyboards say that they are a mouse, too.
- **The last one stays on.** If the touchpad and the TrackPoint are turned off and there is no mouse, the touchpad works all the same, and its tab says so. Otherwise somebody who comes back without the mouse would have a pointer that doesn't move. Only the key of the touchpad turns it off then, because it also turns it on again.
- **TrackPoint.** Use it at all, a speed of its own, and what the middle button does: held down, it scrolls, or it is only a button. Below that is a text to try it.
- **Hardware.** The devices by the names that Device Manager has for them, more about the one that is chosen, and the way there.

A speed is written when the knob is let go, everything else at once. While the window is closed, nobody watches the devices.

**A new size of the pointers counts at once** in Doma's own windows, in every app that lets the desktop draw its pointer, and in apps made with GTK, such as Firefox. X11 apps and others that draw their own pointer have it only after they are started again, and the window says so. On a display with a scale, the pointers of X11 apps are smaller than the others, because those apps count in pixels of the display.

**`Ctrl` twice shows where the pointer is.** Three rings close in on it for half a second, white with a dark line on both sides as the pointers are, on top of everything, also of an app that fills the display. It counts if `Ctrl` goes down and up twice within 0.6 seconds and nothing else happens in between: no other key, no click and no scrolling. The app gets its `Ctrl` as always. While the session is locked, on the sign-in screen, and in a window that gets every key, nothing shows.

#### Power Options

The window of Windows 2000 with four tabs: **Power Mode**, **Alarms**, **Power Meter** and **Advanced**. There is no hibernation, and no word about it. A computer without a battery has no Alarms and no Power Meter, and one without a lid says nothing about lids.

- **Power Mode** has two groups, each with a column for *Plugged in* and one for *On battery*. **Power mode** is **Power saver**, **Balanced** or **Performance**, with a few words about each. At first it is Balanced while the computer is plugged in, and Power saver on battery. **When nobody uses this computer** has the times for the displays and for sleeping. Sleep never comes while the computer is plugged in, and after 20 minutes on battery. A mode has no times of its own. One that this computer doesn't have can't be chosen, and a line says so.
- **For now, the mode is also in the panel of the battery** in the tray. Whoever chooses one there gets it whether the computer is plugged in or not, until they sign out or choose the one that Power Options has for that moment. The profile stays as it is, and Power Options says in a line that another mode counts.
- **Alarms:** at 10% a balloon says that the battery is low. It comes once, and again only after the computer was plugged in. At 5% a message stands in front of everything and counts the seconds, and a minute later the computer sleeps. **Sleep now** and **Stay on** are its answers, and closing it is **Stay on**. It goes away by itself when the computer is plugged in. **Alarm action…** says in sentences what an alarm shows and does, and there it can also shut the computer down or do nothing. An alarm that does something always asks first. Neither can be set below 3%.
- **At 2% there is nothing to choose any more.** The system turns the computer off a few seconds later. The message then only says so, and to plug it in, also if somebody has chosen **Stay on** or turned the alarms off.
- **On a locked screen, nothing of this shows.** The message waits behind it, and what is typed for the password doesn't reach it. The computer sleeps all the same.
- **Power Meter** has what is left, each battery by itself and how much it still holds, and **Stop charging at 80%**. Beside that, **Charge fully once** makes an exception, for a journey. A computer that can't stop earlier says so in a line, and one that stops at another number shows that.
- **UPS** appears before **Advanced** when an uninterruptible power supply is present. It shows where the power comes from and how full the UPS is. A desktop keeps its power mode and times during an outage. If the UPS runs low, the warnings name it. A UPS alone adds no battery sign to the tray.
- **Advanced** says what the lid, the power button and the key with the moon do, and whether the display is a little darker on battery. The lid has one choice for both. If somebody has set two with the command, the list shows both.
- **Search** finds it also by *battery*, *lid*, *sleep*, *hibernate*, *power plan*, *performance*, *charge limit*, *screen timeout*, *brightness* and other words that people use for what is in there.

#### Stay awake

For a talk, a film or a long download: no screen saver, no password, no dark display and no sleep by themselves. A cup of coffee in the tray has it, on every computer: grey while it is off and in color while it is on, with **Staying awake until 15:05** beside the pointer, or **until tomorrow, 14:05**. A click opens its menu, with either button. It ends by itself after its time, with **Allow sleep**, and with the session, and nothing of it is in the profile.

- **How long:** *Until I turn it off*, *15 minutes*, *1 hour*, *4 hours* or *1 day*, with a mark at the one that counts. Whoever chooses another one or the same again gets the whole time from now on. It is over when the clock says so, also if the computer has slept meanwhile.
- **Allow sleep** ends it, and is grey while there is nothing to end. During a time it also says until when that goes.
- **Even with the lid closed** is only there on a computer with a lid. As long as it has a tick, a closed lid **locks the session, and everything goes on running,** whatever is chosen in [Power Options](#power-options). The display is off, and Stay awake goes on. It doesn't lock while another display is plugged in, or if the password is turned off for being plugged in or on battery, whichever it is. **Do nothing** in Power Options still locks nothing: somebody has chosen that on purpose. Alone, it turns Stay awake on until somebody turns it off. Another time keeps the tick. The end takes it away, and it isn't remembered. **If the lid is closed when it ends, the lid does what the profile says at once,** so usually the computer goes to sleep and locks: it may be in a bag.
- **The panel of the battery** has one line, **Stay awake** with a tick, which turns it on until somebody turns it off, and off again. How long is up to the cup.
- **What somebody does counts as always:** `Super+L`, **Lock**, the lid without that tick, the key with the moon, and an empty battery. Behind a lock screen that somebody asked for, the displays go off after their time, and only the computer doesn't sleep.
- **Power Mode** in Power Options has the same tick, and one line that the times above don't count now, and until when.
- **Search** finds it by *stay awake*, *presentation*, *caffeine* and *don't sleep*.

#### Sounds and Multimedia

The window of Windows 2000 with the tabs **Sounds**, **Audio** and **Hardware**.

- **Sounds** lists what can happen, with a small loudspeaker before each line that has a sound. Below the list are the sound for the chosen line, which is Doma's, a file of your own or none, and **Play**, which a double click does as well. **Browse…** takes a WAV file of at most 10 seconds, which is then in your repository. **Play these sounds** turns all of them off and on, and the slider says how loud they are. The sounds themselves are described [below](#sounds). There is no list of sound schemes, because Doma has only one.
- **Audio** has the loudspeaker and the microphone in use, each with its slider and **Mute**. **Test** plays a short bell at the left and then a higher one at the right, which Doma makes itself. **Say something** shows how loud it is at the microphone. What is built in is called that, and not by the name of its chip.
- **Volume Control** opens with **Volume…** and from the tray, and is a window of its own: a column for the loudspeaker, one for each app that plays, and one for the microphone. An app with several sounds is one column. It is gone as soon as the app stops, and a line says so if nothing plays. With more than two apps, the columns scroll sideways.
- **The microphone is only on while somebody can see its level.** It goes off when the window closes, on the tabs Sounds and Hardware, while the window is minimized, behind the lock screen, and while the displays are off. The level comes twelve times a second, and nothing else of what the microphone hears.
- **A Bluetooth headset isn't listened to by itself,** because many can't play well and listen at the same time. **Try the microphone** is in the place of the level.
- **A slider that is held only changes the device it was taken for.** If that one is pulled out meanwhile, the next one keeps its own volume.
- **Moving a slider is also the way out of silence,** as in the tray. Only a muted microphone stays muted until somebody turns it on.
- **Hardware** lists the sound devices, also those without a cable, and leads to Device Manager.
- **The sounds and how loud they are belong to the profile,** and nothing else of this does. PipeWire remembers the choice and the volume of each device, also after a restart. A headset that is plugged in takes over, and gives back when it goes.
- **Search** finds it also by *sound*, *volume*, *microphone*, *headset* and *mixer*, and by its name in Windows XP. *Beep*, *startup sound* and *mute sounds* lead to the tab Sounds.

#### Sounds

Doma has a sound for twelve things: signing in, signing out or shutting down, a question, a warning, something that went wrong, a notification, a device that is plugged in or out, a low battery, the Trash being emptied, and the screen being locked and unlocked. They are warm bells over soft strings, and for the Trash a hand crumples a sheet of paper. **D and A,** the first and the last letter of Doma, are in the first sound and in the last one. A question goes up and stays open, a mistake goes down to notes that rub, and what happens often is softer.

Doma stays silent more often than it could play:

- **Never two at once.** While one is heard, and for a second after it began, another one is left out. Only what matters more ends it: a question or a warning comes before the small ones, a mistake and a low battery before those, and leaving before everything.
- **The one for signing in comes once.** Not when the desktop is replaced, and not when the screen is unlocked. Before the sign-in there is no sound at all.
- **Leaving never waits longer than for its sound,** and after 3 seconds not even for that. Most of the time, the apps take longer to close.
- **A film or a game in full screen isn't disturbed** by the small ones: notifications, devices, the Trash and the lock.
- **On a locked screen, only a low battery and mistakes are heard.** If the screen locks by itself, because nobody is there, it does so without a sound.
- **Notifications that bring a sound of their own** don't get another one on top. An app that only changes what its notification says, or calls it unimportant, is silent.
- **Devices that come back after sleeping** aren't new.
- **A virtual screen and a session in a window are silent.**

#### The keyboard

Keyboard Properties and Regional Options are two windows, as in Windows 2000, because many people type German and use English apps. Each has a link to the other.

- **Speed** has how soon and how fast held keys repeat, a field to try it, the light of the keys if they have one, and whether Num Lock is on after the start.
- **Layouts** has up to four, and their two letters are those in the tray. **Add…** looks for a language, a country or a code, and a picture of the keyboard shows what each key writes before anybody has to type with it. Keys that differ from the first layout are yellow, and blue is what AltGr writes. The picture has the high or the flat Enter that is common in that country, because no keyboard says which one it has.
- **The first layout is the one after the start,** and the one for the passphrase of the disk. Beside the list stands that this needs an activation and a restart. If the first one has no Latin letters, such as Greek, the window warns that a passphrase with some can't be typed any more. Nothing is forbidden. With no Latin letters in any layout, English (US) comes behind them, also on the lock screen and at the sign-in, because most passwords and shortcuts need them.
- **The next layout** comes with `Super+Space`, or with Left Alt+Shift, Ctrl+Shift or Caps Lock. The two pairs count when they are let go and nothing else was pressed, so `Alt+Shift+Tab` stays what it is. A shortcut of your own with the same keys comes first, and the window says so. A window that asks for every key, such as a virtual machine, gets these, too.
- **Whoever types keeps their layout** when another one is added or taken out. Another first one is in use at once.
- **Hardware** has what is plugged in to type on, and the way to Device Manager.

#### Networks

The menu in the tray and the page Wi-Fi have one order. The network in use comes first, always, also while it is still connecting. Then come the others in range, the strongest first. What counts is the number of waves, not the percent, and of two networks with as many waves, the one that was found first stays first.

**Refresh** below the list in Control Panel looks for networks again. The list and the selection stay in place. **Looking for networks…** stands beside the button during the scan. The button is available again when the scan has ended and at least three seconds have passed since the click.

**Nobody hits another network because the list has moved.** In the open menu, and in Control Panel while the pointer or the keyboard is in the list, no network changes its place. One that vanishes turns gray and stays. A new one goes where it moves nothing: at the end of the list in Control Panel, and right below the network in use in the menu, because that grows upwards. The next time the menu opens, and as soon as nobody is in the list, everything is in its order again.

At the right end of each line, a small lock says that a network needs a password or a sign-in, and beside it is the signal. A tick is before the network in use.

Below **Not in range**, the page Wi-Fi has the other networks that this computer remembers, by their names. All of them can be forgotten there, and **Include the password in my repository** works for each one that has a password, connected or not. A password that only the repository has is there, too, so that it can be taken out again. The menu in the tray leaves these networks out.

For a network that Doma joined with a user name and password, the same tick box includes [both in one encrypted file](PROFILES.md#wi-fi-sign-ins). Doma can restore PEAP with MSCHAPv2 as it set it up. If it can't reproduce a connection's settings, such as a certificate used to check the server, it says so and leaves the connection alone.

#### Tailscale

The page has one thing to do at a time: **Turn on**, **Your changes** until that is active, **Sign in…**, and then the devices.

- **Signing in** happens in the browser, and the page goes on by itself when it is done. Its address is on the page, too, so that a phone will do. **Use a server of your own** is for whoever runs one, such as Headscale. It is there while the page waits for the browser, too, and leads back to Tailscale's own server. If an admin has to let the computer in, or the sign-in has run out, the page says so.
- **At the top** is who has signed in, and **Disconnect** or **Connect**. That keeps the sign-in. **Sign out…** asks first, because what was chosen here is forgotten.
- **The devices** have a name, an address, and when they were last seen. Whose they are shows only if there are some of other people. Those that are offline are pale. **Copy name**, **Copy address** and **Open a terminal with SSH** are buttons and in the right-click menu, and a double-click opens the terminal.
- **The exit node** is the device through which everything goes to the internet, or **None**. If it goes offline, nothing reaches the internet, and the page says that. Printers and others in the local network can stay reachable meanwhile. This computer can offer itself as one, but not while it uses another. An admin of the network has to allow that first, and those words lead to the page of Tailscale for it. It also only works if the other devices may connect to this computer, and the page says so if not.
- **The tab This computer** has what this one is for the others: whether it offers itself as an exit node, and whether they may connect to it.
- **Let the other devices connect to this computer** is part of the profile, as is the switch that turns Tailscale on. Everything else stays with Tailscale on this computer, and so does the sign-in.

#### Starts by Itself

After a sign-in, a balloon says if something [was put away](SECURITY.md#nothing-starts-by-itself). It stays for 30 seconds, and after that it is in Notification Center with both buttons.

![A balloon with a yellow shield: Something wanted to start by itself. nix-update.service in your home folder isn't declared. It was put away. The buttons are Show it and Allow](images/security-options/started-by-itself.png)

- **One thing, one click.** A service, the link that turns it on and the script that it starts are one thing, and so are all changed settings of one file. **Allow** lets it start from the next sign-in on.
- **More than one:** the balloon names the first and counts the others, and its only button is **Show them**. Nobody allows something unseen.
- **Allow does nothing in the first 0.7 seconds,** so a click that was meant for something else allows nothing.
- **Show it** opens **Starts by Itself** in Control Panel. **Put Away** has what went, with **Allow**, **Show it** in Explorer, and the check box that turns all of it off. **Allowed** has what may start, and **Put away** for each.

![Starts by Itself in Control Panel. A list with the alias st of Git, nix-update.service and ~/.bashrc, what each is and when it was put away. Below it, where the selected one belongs, and the buttons Show it and Allow. The check box Put away what isn't declared is on](images/starts-by-itself.png)

#### Default Programs

Windows 2000 had File Types for this, and Windows XP **Set Program Access and Defaults**. The owner [chose](DECISIONS.md) a window with two tabs. Its icon is a window with a white tick in a round green circle.

![The tab Programs of Default Programs: a field with an icon for Web browser, E-mail, Pictures, Text, Music, Videos and PDF. Music and Videos say None. Below is the ticked box Ask me when an app wants to change one of these](images/default-programs.png)

![The tab Files and links: a list with Kind, Ending or link and Opens with. Web addresses, E-mail addresses, Claude links and Telegram links are first, and then the kinds of files. Below is Change…](images/default-programs-files.png)

- **Programs** has a field for each of the seven that people look for. It lists the apps that say they can open such things. **Web browser** sets web addresses and web pages together, and its list has real browsers first, and then apps that only take addresses, such as ChatGPT. The other fields set what the chosen app can open. GIMP gets PNG pictures, and WebP pictures stay where they are.
- **A field shows who gets it now,** also if nobody has chosen. *Several programs* means that there isn't one app for all of it, and *None* that no app is there. An app that is in the profile and not on this computer shows by its ID, with *not installed*.
- **Files and links** has every kind that an installed app opens or that the profile names. Links are first. **Change…** or a double-click opens the same small window as **Open with** in Explorer. For a link, it has only the apps that know this kind. **No choice of my own** is its first line for a kind that has a line in the profile, and takes that away. The app that had it before opens it again. If there was none, it stays with the one that you had chosen.
- **Ask me when an app wants to change one of these** is about [this question](#an-app-that-wants-to-open-your-files-and-links). What you choose in this window asks nothing. It is a [switch of the profile](PROFILES.md#security), and also in Security Settings.
- **It follows,** while it is open: a new app, one that is gone, and a choice that somebody made elsewhere.
- An address opens it at one place: `doma:settings/default-apps/web`, or `doma:settings/default-apps/files` for the second tab.

#### Security Settings

Windows 2000 had its Local Security Settings, and Doma has one small window with a line for each piece that protects. All of them are on at first. ([Proposed](DECISIONS.md#filled-in-by-these-docs): the window and its words)

![Security Settings: a line for Protected files that leads to its window, and below that nine boxes, all of them ticked. Use Doma Keys in Firefox, SSH, Git and gh. Ask before a program becomes root, before a new project starts something, before an app takes over links or files and before a push with a key in it. Put away what starts by itself. Look for keys in your files and for known holes in packages. Leave out packages that are too new, with a field for the days. Beside each stands whether it counts at once or after an activation, and six have a link to their window](images/security-settings.png)

**Programs that don't have to ask** is one more line below Doma Keys, as long as something is allowed [always](DOMA_KEYS.md#always): *Claude Code may always use a key at GitHub.* Its link leads to **Allowed now**. Without any, the line is gone. With it, the lines scroll, because all of them don't fit on the screen of a small laptop.

- **Each sentence is right below its box,** and the space is between the lines, so that you see what belongs together.
- **A box turns one piece off** and says in a sentence what it does. A click counts for the [profile](PROFILES.md#security) at once, without a question, because it is the owner's computer. For some, a program from outside Doma [needs your yes](SECURITY.md#sensitive-settings).
- **At the right stands when a change counts:** *Counts at once* or *Counts after an activation*. Once something is changed and waits, it says *Not active yet* instead.
- **A link leads to the window of a piece,** with what it has found: Protected files, Doma Keys, Default Programs, Starts by Itself, Keys in your files and Known holes. Their own boxes change the same line. **Protected files has no box here,** because its switch isn't in `doma.toml`: **Protect these files** in its own window turns it off.
- **How old a package has to be** is a number from 1 to 365. It counts when you leave the field, so nobody goes through 1 day on the way to 14. Without the tick the number is grey, and a new tick brings it back as long as Control Panel is open.
- **The question before a risky paste** isn't in here. It belongs to [Terminal](SECURITY.md#a-paste-into-terminal), in its own settings.

### Software

Software offers everything in nixpkgs. It opens with a list of apps in the order of their names. None of them is recommended, goes first or is selected before somebody chooses one. Search finds all others. **Everything** and **Installed** are two tabs.

1. Find Blender and choose **Install**.
2. Doma adds Blender to the profile and downloads it. The list says **Downloading**, and beside the app is a bar. Then Blender is in the Start menu and in Search. There is nothing to activate, and [no other app changes](ARCHITECTURE.md#which-version-an-app-has).

**Remove** works the same way in reverse, after a question, and also ends a download that isn't over yet.

**A few apps need a part of the system,** such as Steam ([why](ARCHITECTURE.md#apps-that-need-a-part-of-the-system)). Software says so before the click: *It becomes a part of the system. That takes some minutes, and you activate it at the end.* Such an app waits in **Your changes** until you do.

**Apps from Flathub** come after those of nixpkgs, with *Flathub* beside the name. There are only those that nixpkgs doesn't have. While the list is fetched for the first search, the line above says *Reading the list of Flathub*. **Installed** also has the apps that you opened [from a file](APP_ISOLATION.md#from-a-file), with *A file* beside them.

**Debian package** beside an app means Software can get it from Debian or from a publisher’s repository. **From** says which one. When you stop typing in **Everything**, Software checks the lists for that search. When a newer version is available, **Version** and **Available** show both versions. Close the app and choose **Install** to get the newer one. It keeps the app’s settings.

**File > Settings…** opens **Software Settings**. Under **Debian packages**, **Find apps in repositories listed by Debian (extrepo)** is on to begin with. With it off, Software still looks in Debian itself and in the repositories you added. **Add…** opens **Add Repository**. Enter the address, suite, component, address of the signing key and SHA-256 of the key file from the publisher. **Add** puts the repository in the list. Select one and choose **Remove** to leave it out. **OK** in Software Settings saves both the list and the checkbox in [the profile](PROFILES.md#settings-in-domas-apps). **Cancel** discards both changes. Installed apps stay on the computer either way.

**If an app can't be had,** Software and **Your changes** say why, such as *The download broke off. Nothing has changed, and what has arrived is kept.* All other apps come and stay as if nothing had happened.

### Install an App

![Install an App: Install ZCode? Version 4.2.4, from ZCode-4.2.4-linux-x64.deb. It goes into the Start menu. It asks before it uses your files or the internet. The box Add ZCode to my profile, for my other computers is ticked. Below it is the address of the file, and a green tick: The same file is there](images/app-wizard/install.png)

A double-click on [an AppImage, a `.deb` or a `.rpm`](APP_ISOLATION.md#from-a-file) opens this wizard, as in Windows 2000. Each file has a window of its own, with a button in the taskbar.

1. **Doma looks at the file.** Nothing of it runs.
2. **The app, with its version and the name of the file.** If the browser has kept the address, it is filled in, and the box for the profile is ticked. Doma compares your file with the one at the address. While it does, and if another file is there or nobody answers, **Install** is off. **Try again** compares once more.
3. **The progress.** **Cancel** stops it, and everything is as before.
4. **The end,** with **Open ZCode now**. **Cancel** is off there, because it is too late for that.

Without the tick, the address can't be changed, and the app stays on this computer:

![The same page without the tick. The address is empty and grey. ZCode is then only on this computer. You can add it to your profile later: open this file again](images/app-wizard/only-here.png)

![Installing ZCode. You can go on working meanwhile. Unpacking ZCode-4.2.4-linux-x64.deb, with a bar below it](images/app-wizard/installing.png)

![ZCode is installed. It is in the Start menu and in your profile. Commit and push it in Your changes, and your other computers can get it. Open ZCode now is ticked. The button is Finish](images/app-wizard/installed.png)

**If you have the app from another file,** the wizard updates it. A warning below the address names both sites if the new one is on another site than the one in the profile. Without the tick, only this computer gets the new version.

![Update ZCode? You have version 4.2.4. This file is version 4.3.0. The new version takes the place of the old one. Its settings, its sign-ins and what you allowed stay. The box Update it in my profile, too is ticked](images/app-wizard/update.png)

**If the app came from exactly this file,** there is nothing to install. **Open** opens it. If it isn't in your profile yet, the box and the address are there, too, and the button is **Add**.

**If something doesn't work,** the window says why, with **Try again**. After a failed installation, **< Back** leads to the page with the address.

### Doma Update

Doma Update is the one window for choosing a source, looking for updates and putting them to work. The Start menu, Control Panel and [System Properties](#system-properties) all open it. If it is already open, it comes to the front.

```text
┌──────────────────────────────────────────────────────────────┐
│ Doma Update                                            _ □ × │
├──────────────────────────────────────────────────────────────┤
│  (o)  Building Doma                            [ Check now ] │
│       Doma will activate the update when the build finishes. │
│ ┌ Where updates come from ─────────────────────────────────┐ │
│ │ [Folder     ▾] [/home/mira/Projects/doma-os  ] [Browse…] │ │
│ │ Current commit  5ec3c54e        Latest commit  1d81dfff  │ │
│ │ 3 commits behind                                         │ │
│ └──────────────────────────────────────────────────────────┘ │
│ What’s new in Doma                              View details │
│ ┌──────────┬───────────────────────────────────────────────┐ │
│ │ Commit   │ Changes                                       │ │
│ │ 1d81dfff │ Pin the activation helper with Steam support  │ │
│ │ dc4227e8 │ Allow the pinned Steam layouts and links      │ │
│ │ a541e640 │ Pin the checked Folder update fixes for main  │ │
│ └──────────┴───────────────────────────────────────────────┘ │
│ 18 of 30 packages built    Building doma-explorer and 2 more │
│ [■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■■                       ] │
│ You can close this window and come back later. [Stop] [Close]│
├──────────────────────────────────────────────────────────────┤
│ Checked today at 14:00      │ Build server  •  This computer │
└──────────────────────────────────────────────────────────────┘
```

**It looks by itself when it opens,** unless somebody has looked in the last ten minutes, and Doma also looks once a day. **Check now** asks again. A check for ordinary updates downloads nothing but the answer, because you may be on the internet through your phone. If the daily check finds something new, a balloon says so once, and a click opens the window.

**Where updates come from** shows the [source](INSTALLER.md#where-doma-comes-from) and just the fields it needs. **Browse…** shows folders in place of the list of changes. **Other versions…** uses the same space to choose a release or pin a commit. **Check now** shows what would change, with one warning if the code will run with full rights and Doma cannot verify it as an official release. **Cancel** leaves the source alone. **Use this source** prepares the reviewed version. When it is ready, **Activate** switches to it. You can close Doma Update and come back to the build or the **Activate** button.

**Apps from [Flathub](APP_ISOLATION.md#from-flathub)** are in the same list, with *New version from Flathub.* None is marked as a security fix, because Flathub doesn't say. **Install** gets them beside the old ones and puts all of them into the profile in one step, also if the rest of the system stays as it is. If one can't be had, it keeps its version, the window says why, and the others go on.

**For a folder,** **Current commit** is the one the running Doma was built from. **Latest commit** is the one checked out in the folder on this computer. Beside them stands how many commits the running Doma is behind. **+ edits** marks uncommitted changes on either side. Even when the commits are the same, the files can differ. The list shows the new commits, newest first. If the history has split or a commit is unknown, the window says **Count unavailable** and shows the changed files it can find.

**Install** builds and activates what is in the selected folder when you click, including edits and deletions of tracked files. If you undid the edits since the check, there’s nothing to build. When the folder matches, the next check looks for package updates.

**Everything is said before the click,** and never as more certain than it is:

- **How much there is to download.** If only Doma is newer, its size is known: *About 130 MB to download.* With new versions of apps, nobody knows the whole size before, so it says *More than 68 MB*. The bar shows how much has arrived out of the total as soon as it is known. Until then, only the amount received appears. Beside it stands the first package on its way and how many others are coming with it.
- **How it ends.** A new kernel needs a restart. In every other case, only the finished system can tell: *A restart may be needed at the end.*
- **What comes along.** Changes of yours that aren't active yet take effect together with the update, and it names them. If you change something else while the update is on its way, nothing takes effect by itself. The window says *One step is left*, names your change, and waits for **Finish**.

**Install does everything:** it downloads the new versions, builds them, tries them out on this computer, takes them into your profile and activates them. You can go on working, and also close the window, because the profile service does all of it. If no restart is needed, that was the only click, and your windows stay open. Otherwise the window offers **Restart now** and **Later**, and nothing changes until you restart. While Doma itself is replaced, the window is replaced as well, and comes back with how it ended.

**While Doma compiles,** the same bar counts the packages built in this step, such as *18 of 30 packages built*. The number can change as more work turns up. Beside the count stands the first package still being built and how many others are being built alongside it. Until the total is known, only the words appear. For a folder, the status bar names the selected [build server](DEVELOPMENT.md#building-rust-on-another-computer).

**Stop** is there until the new versions are in your profile. It ends the work and the download at once, and everything is as before the click. What has arrived completely is still there for the next time, and the window says how much that is.

**What is new in Doma** stays in the middle of the window during the download and the build. For a release, these are the lines [In short](DEVELOPMENT.md#in-short) of its page. For a branch on GitHub, they are the titles of the newest commits, five at most, and how many more there are. **Read all** opens the page in the repository that your Doma comes from.

**View details** shows changed files and package updates in the same space. **Back to summary** brings the list of changes back. New versions are tested together, so they go in together, and nobody can leave one out. The list names what people wrote about the new versions, so now and then one more line shows up after the click. After more than two weeks without a look, it only says since when there is something newer. If you don't like an update, the version before it is in [History](#history). Computers that share a profile use the same versions, so an update on one reaches the others with their next **Get changes**.

**Every trouble has one sentence and one button:**

| What it says | What helps |
| --- | --- |
| There is no network | **Check now**, once you are connected |
| The download broke off | **Try again**. What has arrived is kept |
| The disk is full | **Try again**, and a link to Storage in Control Panel |
| The new versions don't work together yet | **Try again**. It says why, and nothing has changed |
| The new Doma isn't finished yet | **Check now**. Nobody has uploaded [the finished programs](ARCHITECTURE.md#finished-programs) yet. A link compiles Doma on this computer, which takes long |

### History

History shows how your desktop got here. Every commit is a version. It shows its message, the computer it came from and what it changed, in plain words. History is in the Start menu under **Programs**, **System apps**.

**Your changes** on the toolbar opens [Your changes](#your-changes). **History** there brings you back. If the window is already open, it comes to the front with the same selection, ticks and draft message.

1. Click a version. History shows what would change, and whether that works right away or needs a restart.
2. Choose **Go to this version**, and the desktop changes while you watch. **Back** and **Forward** move one version at a time. If only settings and apps differ, that takes no longer than a moment, because the system stays the same.

```text
┌────────────────────────────────────────────────────────────────┐
│ History                                                  _ □ × │
├────────────────────────────────────────────────────────────────┤
│ < Back   > Forward  |  Show diff  |  Your changes              │
├────────────────────────────────────────────────────────────────┤
│   Day      Version                   Made on   Going there     │
│   Today    Set up my animation...    desktop   You are here    │
│   Today    Warmer night light        desktop   Right away      │
│ > Monday   Firefox and printing      desktop   Right away      │
│   Monday   System update             desktop   Needs a restart │
├────────────────────────────────────────────────────────────────┤
│ Firefox and printing                                           │
│ Going there removes Blender and its shortcut.                  │
├────────────────────────────────────────────────────────────────┤
│ Earlier versions stay for 7 days        [ Go to this version ] │
└────────────────────────────────────────────────────────────────┘
```

Going back is a visit. Newer versions stay on the timeline, and Your changes says which one you are looking at. From there:

- **Return** takes you back to where you were.
- **Keep this version** makes it the current one, as a new commit on top.

Changes you hadn't committed become a version of their own before you leave, so you can return to them too. If you change a setting during a visit, Doma asks whether to keep this version first.

Earlier versions stay on the disk for 7 days, with their apps, unless you change that in Control Panel. The one before the current version always stays. Older ones remain on the timeline. Going there takes longer, because Doma has to download or build them again.

Some things stay as they are, whichever version you visit:

- **Your files and the data of your apps.** An older app can meet data from its newer version, and some won't open it. Firefox is one of them. History names the apps that would become older.
- **Your choices about files.** A folder you keep today stays kept, and a file you left out or encrypted today stays that way.
- **Files in your repository.** They don't change either. To get an older one back, use **Earlier versions** in Explorer.
- **Your hardware and your secrets.** Last month's display layout and Wi-Fi password don't come back.

### Your changes

**Control Panel > Git > Automatic changes** has two boxes, both ticked at first. **Commit my changes automatically** waits until you close the window or leave it alone for 30 seconds. Try several wallpapers in that time and only the last one goes into History. A folder has to be safe first, an app installed and an update activated. You still commit files you edit by hand.

**Push my commits automatically** sends new versions to your private repository after a commit. If another one follows within two minutes of the start of that push, it waits for the rest of those two minutes. **Push** in this window always works right away. Doma also tries once more at sign-out, without holding you up. If it couldn't send something, it stays here.

The sign in the tray opens this window. It answers four questions, and keeps them apart because each has a different answer:

- **What is new in my repository?** Commits that this computer doesn't have yet. **Get changes** shows what they would change here, and puts them together with your own. If you changed the same setting or file here and there, Doma asks which one to keep.
- **What isn't active yet?** Changes that still need a build, a sign-in or a restart. An app that is being downloaded is here with a bar, and leaves the list by itself. After an update, a part such as the unlock screen can be left over that only shows at the next start. It waits here with **Restart…**, and nothing else has to wait for it.
- **What isn't committed?** Edits to the profile, and to the files you included, since the last commit.
- **What isn't pushed?** Commits your repository doesn't have yet.

**Profile folder** beside **Show diff** opens your profile repository in Explorer. Its usual place is `~/.config/doma`. **History** opens [History](#history). In a narrow window, **Get changes** and **Push** show only their icons. Rest the pointer on either one to see its name.

If a file can't be encrypted until you make or use a recovery key, **Recovery key…** beside the warning opens **Users and Passwords** at the recovery key. You decide there what to do.

From here you review the diff, commit the changes you pick and push. A right-click on a change offers **Discard…**, and so does `Delete`. It works for several selected changes, and for all of them with a right-click below the list. Doma asks first. Then a setting goes back to how it was, and a file you included goes back to how it was in the last version. The state before stays in History, so nothing is lost. A file that is new has nothing to go back to: Doma says so, and never deletes it. **Show diff** shows the TOML itself. For plain words, there is [History](#history). A question without an answer takes no room: the status bar says that everything is active, or that there is nothing to push.

**The first time you choose Commit** on a computer that lacks either your name or your email in the profile repository, Doma asks for both. It fills in what you already set there. **Save and commit** saves the details and commits the changes you picked with the message you wrote. **Cancel** leaves the ticks and message in place. Anyone who can read the repository can see the author of each commit. You can use the noreply address GitHub gives you.

```text
┌──────────────────────────────────────────────────────────────┐
│ Your changes                                           _ □ × │
├──────────────────────────────────────────────────────────────┤
│ Get changes   Push  |  Show diff   Profile folder  | History │
├──────────────────────────────────────────────────────────────┤
│ Not committed                                                │
│     Change                                          When     │
│ [x] Blender installed                               13:31    │
│ [x] Super + B opens Blender                         13:33    │
│ [x] Wallpaper: Harbor                               13:34    │
│                                                              │
│ Message  Set up my animation studio            [ Commit ]    │
├──────────────────────────────────────────────────────────────┤
│ Everything is active. Nothing to push.                       │
└──────────────────────────────────────────────────────────────┘
```

### System Properties

System Properties says what this computer is and what runs on it. It is a sheet with tabs, as in Windows 2000, and no other window is about Doma itself. A right-click on **My Computer** and **Properties** opens it, and so do `Super+Pause`, the Start menu, Control Panel, and **Help > About Doma** in every app.

| Tab | What is there |
| --- | --- |
| General | The version of Doma, its commit and the NixOS below it. Whose computer this is. Its model, processor, memory and graphics, and since when it has been running. A link opens [Doma Update](#doma-update) |
| Computer name | The name in your profile and the one on the network. A new one goes into the field, and **Rename** takes it |
| Hardware | What is built in: disks and what is free on them, displays, network, sound, and how much a battery still holds of what it held when it was new. **Device Manager…** shows the rest |
| Advanced | A group with a button each. **Your profile** has the version that runs, with its commit, and **History…**. **Startup and Recovery** says how to start an [earlier version](#before-the-start) and what the [recovery key](SECURITY.md#secrets) is for, and **Recovery key…** leads to where it is made or typed in. **Problems** has **Event Viewer…** |

A line that nobody knows anything for isn't there. All of this is read once, when the window opens. Search finds the tab Advanced as *Startup and Recovery*, and also by *boot*, *restore* and *earlier version*. An old shortcut to `doma:system/updates` opens Doma Update directly.

### Device Manager

Device Manager shows what is built into this computer and plugged into it, as a tree: batteries, cameras, displays, network adapters and so on, each group closed. **What has a problem has a yellow mark with an exclamation mark, and its group is open.** The status bar says how many devices have one. A radio that is switched off has a red cross, and is no problem. Under **View**, the same devices can stand below what they are plugged into.

It opens from **Hardware** in System Properties, from the Start menu under **Programs**, **System apps**, from Control Panel, and from Search, which finds it as *drivers* and *devmgmt*, too.

A double-click opens the properties of a device. **General** says what it is, who made it, where it is, and in plain words how it is: *This device is working properly.* If something is wrong, it says what, and what helps:

| What is wrong | What it says to do |
| --- | --- |
| Linux has no driver for it | Look for an update, or ask on the web with the details |
| Its driver couldn't start it, or isn't running | Restart, or go back to a version in History in which it worked |
| The driver didn't find a file with firmware | Look whether `hardware.toml` turns firmware off, or for an update |
| A USB port was switched off, or what is in it doesn't say what it is | Try another port, a cable, or a hub with a power supply of its own |
| A battery holds less than half of what it held when it was new | Think about a new one |
| A disk expects to fail | Copy the files to another disk now |

**Driver** has the name of the driver, its version, its file and its firmware. **Details** has the numbers. **Copy as text** puts all of it on the clipboard, for a question on the web. Serial numbers and addresses are left out, unless you tick them.

A device that is plugged in shows by itself, and at rest the window does nothing. It reads what everybody may read: the files of the kernel, what udev, UDisks and NetworkManager know, and the kernel's messages in the journal. It changes nothing. Wi-Fi and Bluetooth are switched in Control Panel.

### Printers

The folder of Windows 2000: **Add Printer** first, then an icon for each printer. The default one comes next and has the black tick, and one that needs you has a yellow mark. The pane at the left says what the selected printer does, such as *Printing page 2 of 5*, with links for what one does most. It opens from the Start menu under **Programs**, **System apps**, from Control Panel, and from Search, which finds it as *queue*, *spooler* and *printers and faxes*, too. `Alt+Up` and **Back** lead to Control Panel.

- **While printing is off,** the folder says so and has one button, **Turn On…**. It writes the setting into the profile and opens Your changes, where the owner activates it, as with an app. Afterwards the folder fills by itself.
- **Add Printer** lists what is switched on, in the network and on USB, and looks again every few seconds while the list shows. **What it needs** says **Nothing** or **A driver**. It never asks for a port or a maker. For a printer that isn't in the list, there is **By its address…**. Doma asks a printer what it can do before it calls it ready, and on the last page it gets its name, prints a test page, and becomes the default one if you want. **Cancel** there takes it away again.
- **For a printer that needs a driver, Doma finds it.** The printer says its maker and model over the cable or the network, and Doma looks that up in a list of its own, without the internet. **Add Printer** then shows the one driver that fits, and how much there is to download. **Install** writes it into the profile, downloads and activates it, and adds the printer, all in the same window. What else waits in Your changes is activated along with it, so the page names that first, and if something new comes up meanwhile, Doma asks again. The window can be closed: the work goes on, and a balloon says when the printer is ready. **Cancel** stops it and takes the driver out of the profile again.
- **Choose…** has the list by maker and model, as in Windows 2000, for a printer that doesn't say clearly what it is, has one name with several others, or only an address. Models without a driver are grey, and the line below says why.
- **Only free drivers, and they are small:** brlaser for Brother and others, SpliX for Samsung and Xerox, and the two of Epson. For a printer that needs another free one, such as most older ones of HP, the page says **There is no driver for it in Doma yet**. If only its maker has one, it says **There is no free driver**, and why. Somebody who knows Nix can add any driver with code of their own.
- **With the last printer that needs it, a driver can go, too.** **Remove…** offers that with a box that is empty at first. Your changes has it afterwards.
- **What waits** has a window for each printer that can stay open. **Pause**, **Go on**, **Start again** and **Cancel** are for the document that is selected, and without one the first two are for the printer. **Start again** begins with the first page.
- **Properties** has the name, the place, what the printer can do, the tick for the default one, and a test page. A name or a place counts as soon as one leaves the field.

**The sign in the tray** is there only while something is printed or waits, with a yellow mark if the printer needs somebody. Its menu cancels the document, pauses the printer and opens the folder. **A balloon says what is wrong in plain words,** once for each thing: *Canon TS5300 has no paper. “Boarding pass” waits for it, and goes on by itself.* It goes away when that is over, and a click on it shows what waits.

Not every printer says which page it is on, how many a document has, or how much toner is left. Then those words are missing. Scanning isn't part of Doma.

### The print window

Notepad (`Alt+P`), Paint (`Ctrl+P`) and Picture Viewer (`Ctrl+P`, a button in the row and the right-click menu) open the same window with **Print…**. At the left are the printer, the pages, the paper and the margins, and at the right is the page as it comes out. Every change shows there at once, so there is no **Page Setup**.

- **Only what fits shows.** **On both sides** is there if the printer can do it, and **Without colors** only for a printer with colors. A text has pages to choose from: all, what is selected, or only some, such as *2* or *1-3, 5*. A picture has a size: as large as the page allows, or its own at 96 pixels to an inch, if that fits. One that is wider than high turns the page by itself.
- **PDF file is always in the list of printers,** also without a printer and with printing turned off. The button says **Save…** then and opens the dialog for files, which asks before it replaces one. Letters in the file are outlines of Doma's own font and can be searched and copied.
- **Margins** are 2 cm, 1 cm, 3 cm or none, and never less than what the printer can reach. The name of the file at the top and the number of the page at the bottom can be left out.
- **It remembers** paper, margins, both sides and the two lines, for each app. Pages, copies and the direction start fresh each time. The printer is always the default one, so that nothing comes out in the wrong room.
- **After Print the window is gone,** and the sign in the tray shows the rest. If something goes wrong before that, a small window says what.
- **A long text holds nothing up.** The window opens with the first page and counts beside that. Until it is done, it says **All** without a number.

Picture Viewer prints a picture in its full size, up to 48 million pixels, and turned as it shows. Of one that moves, that is the first picture. Firefox and other third-party apps have print windows of their own.

### Event Viewer

Event Viewer shows what the system, Doma and apps have written into the journal, line by line, as in Windows 2000. At the left are the logs, and at the right is a list with type, date, time, source and message, the newest first. A click on **Date** begins with the oldest. It opens from the Start menu under **Programs**, **System apps**, from Control Panel, and from Search, which finds it as *logs*, *journal* and *eventvwr*, too.

| Log | What is in it |
| --- | --- |
| Apps | What your own programs have written, and that one of them has crashed |
| As root | What has become root, and who allowed it. [Below](#as-root) |
| Protected files | Which program wanted [what is protected](#protected-files), who started it, how often the guard allowed or refused it, and your answers. **Properties** gives the operation and why it was allowed. As for root, what is allowed right now stands above the list, with **Take back**. **Allow...** for a selected refusal opens the same window as in the balloon |
| Doma | Doma's desktop, apps and services |
| Security | Signing in and out, wrong passwords, `sudo`, and what the kernel watches |
| System | The kernel and all other services |

**The type is what the source says,** and no word in the text changes it: a red cross, a yellow triangle or a blue i. The exception is a short list of lines that the kernel writes at nearly every start of many computers, as an error, although nothing is wrong. They count as information, and their properties say so. The list is in `apps/events/src/known.rs`. Nothing is hidden.

- **The same line many times in a row** is one row that says how many times. A click on its box shows all of them. The menu **View** turns that off.
- **A double-click opens the properties,** with the whole text, a button that copies it, and arrows to the line above and below.
- **Filter** leaves out by type, source, words and time, and the list follows while one types. The tool then looks pressed, and the status bar says **Filtered**. A search for words reads the journal itself, so it stops after 4 seconds. A line above the list says how far it got, and **Search on** goes on from there. So does a list that one and the same line fills page after page.
- **Save** writes everything that fits the filter into a file, up to 100,000 lines.
- **Refresh** shows what is new. As in Windows 2000, the list doesn't change by itself: a line that one reads doesn't move away, and at rest the window does nothing. Older lines come when one scrolls.

**Copy for help** makes a text for whoever helps: the minute around a line, the last hour, everything since the start, or what the list shows. Names, addresses and passwords are [left out](SECURITY.md#a-text-for-whoever-helps), and the window shows the whole text before anything is copied.

#### As root

This list isn't from the journal. The guard keeps it, because only it knows [who was behind a command](SECURITY.md#becoming-root).

<img src="images/security-options/everything-as-root.png" width="760" alt="Event Viewer with the list As root: time, program, command, who started it, and the answer, which is Allowed once, No or Typed">

- **Answer** says how it came to that: **Allowed once**, **Until 17:40**, **No**, **Typed**, **Your click** in one of Doma's windows, **Nobody answered**, or **Not allowed**, if a program had heard no too often.
- **The properties** have the whole command, its folder, and the way from the first program to the last.
- **What is allowed right now** stands above the list, such as *Until 17:40, everything that Claude Code in doma-os starts may be root.* **Take back** ends it.
- **Filter** looks for words and days, and **Save** writes the list into a file.
- **Event Viewer opens with a log again** the next time, and not with this list.

The owner of the computer may read all of the journal. Somebody who isn't in the group `wheel` sees only what their own programs have written, and a line above the list says that. Lines stay for three months, and take 1 GB at most.

### Services

Services shows what runs in the background, as in Windows 2000: a list with a plain name, what it does, whether it runs, how it starts and its memory. The name that systemd has for it stands beside in grey. At the left is what is known about the selected one, and below the list a tick. The owner chose this on 28 December 2026 over a page of Control Panel and a tab in Task Manager.

- **At first, the list has only what somebody may want or not,** such as Bluetooth, Docker and Printing. **Show the system's services** adds what the system needs, in grey and with a lock. Which ones those are, what they are called and what they do is in one file, `crates/units/services.toml`. What isn't in there came neither with NixOS nor with Doma, so it says *Added by you, in your profile*.
- **What says nothing stays out,** also with the tick: what did its part of the start and has ended, and templates.
- **Start, Stop and Restart** count at once and until the next restart. They are in the toolbar, at the left, in the menu **Action**, in the menu of a row and in the properties. If the system needs a service, Doma asks before it stops it and says what happens: *Without NetworkManager, this computer has no network. Stop it?* If the session ends with it, the question says that everything open is lost. Then Doma does it. One that crashes again and again says *Restarting*, and can be stopped. **Start** and **Restart** are grey for what nobody starts by hand, such as the shell of root for repairs.
- **Properties** have **Starts**: *By itself*, *When needed* or *Never*. That is a change of the profile, so it needs a build and an activation, and the window says how far that is. *When needed* is there only if a socket, a name on the bus or a timer can start it. What the computer can't start or be repaired without always starts as it comes: systemd's own services, the message bus, the sign-in, polkit, Nix and Doma's helpers. There the choice is grey, with a sentence why. If somebody has written it into the profile by hand, the build refuses it, and here it can be taken back. Below are the last lines of the journal, and **All in Event Viewer** shows the others.
- **Switches of the profile are rows, too.** Printing, Tailscale and Bluetooth are there while they are off, with *Never*, and choosing another way turns them on. **Index files for Search** is one of them: the session reads it itself, so it needs no build.
- **The list follows systemd,** which says when something is different. Only the memory has no such signal. It is read when somebody looks at the window, and every four seconds while the window is in front. Files that the kernel keeps only because there is room don't count.

Services of the session, such as sound, are in the list with the tick. They start and end with the session, so how they start can't be changed here.

### Protected files

![The window Protected files: a list with SSH keys, the GitHub token, Firefox, 1Password, Telegram and the passwords of apps, where each is, and the only programs that may open it. Below are Add folder, Allow a program, Remove and the box Protect these files, and then the sentence that all other programs are refused](images/security-options/protected-files.png)

[Protected files](PROTECTED_FILES.md) can be opened only by the programs on a short list. The window is in Control Panel, under **Security**, and in Search. Every click counts at once.

- **Add folder…** chooses a folder and shows why one can't be protected. Then the programs have boxes: those that have something open in there right now, and the parts of Doma that open what you pick. **Show hidden folders** is for those of other browsers.
- **Allow a program…** has a list of the installed apps, and a field for any other, by its name or its path. Below that stands why one can't be on the list, or what you should know before you click on **OK**.
- **A double-click** shows the programs of one line with a box for each. One of Doma's own list stays there without its tick, so that it can come back.
- **Remove** is called **Protect** for one of the usual six that every program can open. Those stay in the list.
- **Protect these files** is the switch for all of it.
- **What is wrong takes the place of the sentence** at the lower edge, about all of it or about the selected line. **Show what was refused** opens Event Viewer.
- An address opens it at one line: `doma:settings/protected-files/ssh-keys`, or `doma:settings/protected-files/~/Documents`. `doma:settings/protected-files/new/curl,git/~/.netrc` proposes a single file with two programs, for **Protect the file…** in [Keys in your files](#keys-in-your-files). Nothing counts before **OK**.

**The properties of a folder in Explorer have the same,** on the tab **Protected**. There it counts with **OK** or **Apply**, like everything else in that window. A folder that belongs to one of the usual six says so and can't be changed there, and one in another protected folder can get a list of its own.

![The tab Protected in the properties of a folder: the box Only these programs may open what is in here has a tick. Below are Notepad, Paint, Picture Viewer, Snipping Tool and Print with a box each, and the buttons Allow a program and All protected files](images/protected-folder.png)

![A balloon: refused, your SSH keys. A build script of the project shop wanted to open ~/.ssh/id_ed25519, and Claude Code had started cargo there. The buttons are Show and Allow](images/security-options/refused-key.png)

**The balloon** says who wanted what, and who had started it. **Show** opens the list **Protected files** in Event Viewer. **Allow…** opens one window that asks how far that goes, and it is only there if there is something to allow. No other program can send a balloon with this button. If several programs were refused at once, one balloon says so, and each of them has **Allow...** in the list.

![A window: restic wants to open your SSH keys. It names the file and what started it, and offers From now on, or Terminal and everything it starts, for 4 hours. A sentence says that restic copies files to anywhere. Two boxes offer the GitHub token and Firefox as well, and the buttons are Allow and Don't allow](images/protected-question.png)

After the update that brings this, one balloon says once what is protected now.

### Known holes

![A balloon at the tray: a package you use has a known hole. zbus 6.8.0 in doma-os, one message can cut a program off from D-Bus or use up its memory, fixed in 6.10.0. The buttons are Show, Copy for the agent and Ignore this one](images/security-options/known-hole.png)

Once a day, Doma compares the packages in your projects with [the public list of holes](SECURITY.md#known-holes-in-packages). If there is something new, one balloon says so, however many there are. For one package, its text is the title of the entry in that list, with the project and the version that repairs it.

- **Show** opens the window **Known holes**, which is in Control Panel and Search, too. It has a list with each package, what is wrong, where it is repaired and in which projects it is. Below that is what the list says about the selected one.
- **Copy for the agent** copies what an agent needs for the repair: the package, the project, the entries, the commands for Cargo, and how to take a version that is younger than a week.
- **Ignore this one** is about this entry in this project. In the window, **Show ignored ones** brings it back into the list, in grey, and **Warn again** undoes it.
- **Nothing is said twice.** A hole that was repaired and comes back is new.
- **Look once a day** turns the daily look off, and **Look now** doesn't wait for it.

![The window Known holes: a list with zbus 6.8.0, what is wrong, the version 6.10.0 that repairs it and the project doma-os. Below it is the text of the entry, then Show ignored ones, Open the page, Copy for the agent and Ignore this one, and at the bottom Look once a day, Look now and Close](images/known-holes.png)

The look starts ten minutes after you sign in, or at one in the afternoon on a computer that runs for days. Everything else on the computer goes first. On a battery it waits, but no longer than three days.

### Keys in your files

![The window Keys in your files: Doma found 4 keys that every program can read, each with its place and date. A line says what a move changes. The buttons are Move into Doma Keys, Protect the file, Don't warn again and Close](images/security-options/keys-in-files.png)

Doma [looks for keys](SECURITY.md#keys-that-lie-around) that every program can read. The first look comes two days after the first start or the update, so that it isn't one more thing on the first day. A balloon says how many there are. After that, there is a balloon only for new ones. **Show** opens the window, which is in Control Panel and Search, too. It never opens by itself.

- **One row for each kind of key in a file,** the newest first. An SSH key outside of `~/.ssh` that is older than a year is an *Old SSH key*. The list grows with its rows, up to twelve.
- **The line below the list** says what a move changes for the selected key, such as *After a move, Cargo asks Doma Keys for it.* If it can't move, the line says why, and **Move into Doma Keys** is grey.
- **Move into Doma Keys** starts at once and asks nothing. Several rows can move together. The keys of one `.env` always do. Those of SSH in `~/.ssh` open **Move in SSH keys** in [Doma Keys](#doma-keys), which tries them at your server.
- **Before your 24 words are typed,** a window says that the key is in Doma Keys and still in its file, too. **Type the 24 words…** leads there, and **Later** closes it.
- **Protect the file…** opens a small window of [Protected files](#protected-files) with the programs that need this file, as far as Doma knows them. With **OK**, nobody else can open it, and its row is gone.
- **Don't warn again** takes the row out of the list, for good. The same key in another file stays quiet, too, and so does a new key of the same kind in this file. `doma keys lying --all` still shows it.
- **A right-click** has the same, **Show in Explorer**, **Look again** (`F5`) and **Look once a day**, which turns the daily look off.

The look starts at the same time as that for [known holes](#known-holes), and everything else on the computer goes first. After ten minutes it ends, and the next one goes on from there. Files that haven't changed aren't read again.

### Doma Keys

![The window Doma Keys. At the left are all items, logins, SSH keys, tokens, projects and notes with their numbers, and Allowed now, Log, To look at and Deleted. The list shows what each entry is for, when it was used last and by whom. Below it is the login GitHub, with the tabs General, Who may use it, Used and Earlier values: its user name, its hidden password, a one-time code with a small clock, a passkey and the website](images/security-options/doma-keys.png)

[Doma Keys](DOMA_KEYS.md) keeps everything secret. Its window is that of Outlook Express: everything is visible without opening anything. It is in the Start menu, in Control Panel under **Security**, and Search finds each entry by its name. Its program is `doma-keys`.

- **At the left** are the kinds with their numbers, and below them **Allowed now**, **Log**, **To look at** and **Deleted**. **View › Passwords of apps** adds what apps have saved themselves.
- **The list** begins with what was used last. **Find** looks at names, addresses and folders, and never at what is secret.
- **An entry from a vault of 1Password that you share** has the name of that vault in gray behind its title, as in *Router in Family*. A long title becomes shorter and never hides the vault, because others can change the title, too. **General** and Search say *In the vault Family, which others can change, too*.
- **General** has the fields of the chosen entry. A secret is a row of dots, always the same number, and **Show** and **Copy** are beside it. What shows hides again after a minute, with another entry, and when the screen locks. The status bar says what is on the clipboard for a minute.
- **A one-time code** shows by itself, with a clock that empties. Only that clock moves, and only while somebody can see it.
- **Who may use it** says it in a sentence for each kind. For what programs use, it has the choice **Ask, and let me allow it for 4 hours** or **Ask every time**, and what is allowed right now, with **Take back**. For an SSH key and for `gh`, the first one ends with *for 4 hours or always*, and *Claude Code may always fetch, push and sign at GitHub* stands below the others.
- **Used** has the lines of the log about this entry, and a double-click goes to one.
- **Earlier values** has what was there before, dots here, too, with **Show**, **Copy** and **Use it again**.

![Doma Keys with the log: the time, the program, what it did, the entry it used, and the answer, such as Once, Until 17:40, Your click or Not allowed. Below is what the first line was about: 3 commits by Claude Code in shop, with the key PC](images/security-options/doma-keys-log.png)

**The log** says below the list in a sentence what happened, and whether the program saw the value. What only a program has said about itself is in the line **What**. If the log or **Allowed now** can't be read, the window says so, and never that there is nothing.

**Allowed now** has *Always* in the column **Until** for what has no end. Below the list stands *Always, until you take it back. Every program of yours can start it*, and **Program** says which one it is: *claude-code from nixpkgs, in every version*. In the log, the answer is *Always*.

**To look at** has one line for each thing, and one for many of a sort: *laptop knew 400 of these*. Below is what it means and what helps, with a button for that and **Ignore**. Two papers with other words can't be ignored.

**The editor** has the fields that each kind usually has, and **Add** has more. A secret has dots there, too. What is typed over them takes its place, and only **Show** brings the old one. The log has a line for that. A project takes a whole `.env` from the clipboard. **Remove** beside a passkey takes that away with **Save**, and until then the button says **Keep**. If the screen locks while somebody types, it is there again afterwards.

**What can't be undone asks once:** **Delete for good…**, **Forget them all…**, and **Ignore** for a line of **To look at** that stands for many. **Delete** doesn't, because it can be undone for 30 days.

**While it is locked,** the window has nothing in it but a padlock and **Unlock…**. It never says then that there is nothing. If no password opens it any more, it says which one it needs, and has the way with the 24 words and **Start anew**.

**Until the 24 words are typed,** a yellow line above the list says that everything is only on this computer, and the first new entry leads to them. With 1Password, it speaks of what isn't there, too, and it isn't there while 1Password has everything. Its link is **Make them…** if you have no recovery key yet, and **Type them…** otherwise.

**Tools › Computers…** has a line on top that says where the entries are, such as *Everything is in your repository, where laptop can get it*, or why nothing leaves this computer. Below it are your computers with their last change, and **Remove…**, which asks once. A computer that wants to come in shows its name and 12 digits there, with **Let it in…** and **Turn away**. The computer that wants to come in shows the same digits, and **Both show this number**, because it has to know as well who lets it in. **If everything is lost** says which paper opens everything, whether that alone can read your repository, and which removed computers the Git host still lets in.

**The 24 words** is a window with one step after the other. Without a paper, Doma makes the words and shows them once, in four columns, with the mark to write below them, and you type them back. With one, you type them. If your recovery key has another paper than Doma Keys, it shows both marks and takes the words of the one that you keep. On a new computer, the next step is *Are these all yours?*, with the computers in the set, the number of entries and who has changed them last. A set that none of them has made says so in brown. The last step lets the paper find your repository. For GitHub, Doma can do that itself with the token of `gh`. Otherwise it has the line to copy and a button that opens the right page. Without a repository, the end says what the words can't do then, with **Choose a repository…**

**Tools › Put everything back…** lists what came from files of yours, with a box for each, where it goes, and afterwards what came of it: *Is back*, *Was there already* or *Not back*. [Your changes](#your-changes) shows a question with that button before an activation turns Doma Keys off, and so does [History](#history) before it goes to a version without it.

![The window 1Password before the first time: 296 come from 1Password, 3 logins go there, 12 are the same already and 4 get what 1Password has. Below are the vaults Personal and Family with a box each, and the buttons Start and Cancel](images/keys/one-password.png)

**Tools › 1Password…** is a wizard until both are [the same](DOMA_KEYS.md#the-same-as-1password) for the first time, and then a window with three pages.

- **The first page** has three steps: open 1Password, turn on its switch, type the name of the account. Below are links to the two other ways, signing in without the app and a service account. If something is wrong, the sentence is on the same page, with what was typed. The password and the Secret Key have to be typed again.
- **Before anything changes,** the numbers say what will happen, and a box at each vault says whether it takes part.
- **General** says how it is, in large letters, with one button that helps, such as **Open 1Password**. Right after the start, it also says what to do with the add-on of 1Password in Firefox. If a password was changed only here, *1 entry is different* stands there, and never that both are the same. **Vaults** has the boxes, and **Differences** what can't be the same, sort by sort, with a sentence for the chosen one.
- **Many at once** has a page of its own, *Is this right?*, with every name and what **Go on** does.
- **Change passwords in 1Password, too** shows four steps first, because 1Password doesn't promise that a passkey survives that.
- **In the main window,** the status bar has a panel for it, which isn't there while it is off. A phone at the right of a name says that 1Password has this entry, too, and the vault behind a name that others can change it. The editor of a new login says into which vault it goes.

**File › Move in SSH keys…** lists the private keys in `~/.ssh`, moves the chosen ones in, one after the other, and says for each whether its file is gone. For a key that no server knows, **Take the file away** removes it afterwards. **Tools › Options…** has the three switches that the profile has for Doma Keys. The one for Firefox says so as long as Firefox hasn't started with the add-on.

![The window Import with its second page: 7 logins, 1 token and 2 notes come in, each with its name and kind. Below is what is left out: Rental contract, whose attached file isn't taken over](images/keys/import.png)

**File › Import…** is a wizard with three pages: which file, what comes in, and what is left to do. The second one names everything that comes in and everything that doesn't, and never a value. The third one depends on where the file is from. After an export of 1Password, it has the way to [keeping both the same](DOMA_KEYS.md#the-same-as-1password), a box that keeps Doma Keys out of Firefox for now, and a box that deletes the file. Until Firefox has started with the add-on, it says in place of the first box that the other add-on has to stay. That one is only there once the 24 words are typed, and it is ticked if nothing was left out.

**File › Export…** has three ways: an encrypted copy, a table, and SSH keys as files, with a box for each key. It says beside each who could read the file. The question whether everything may go out comes in a window of its own, as for [root](#a-program-that-wants-root).

**Tools › Generator…** shows a new password at once. The slider and both boxes make another one right away. **Use it** puts it into the entry that is open in the editor, or into a new login.

**Tools › Check for leaked passwords…** says first who is asked and what they get to know, and how large the answers are. Nothing goes to the internet before a click on **Check**. Then it lists the passwords that somebody has published, and how often.

### Build Monitor

By default the steel hammer stays in the tray whenever **Build server** is on. Its badge shows the full count of running and queued jobs together, even above 99. The badge is grey with a **0** when idle and red while there are jobs. Point at the hammer to see how many jobs are running and how many are waiting.

![The hammer counts three builds while the bell shows one unread notification](images/builds/hammer.png)

Click the hammer to see the jobs. Each shows the project, branch and Cargo command or **Install from a folder**. The bar counts crates in a build, tests in the current suite or packages downloaded and built for a Folder update. The total can grow as more packages turn up. While the total is unknown, the panel shows the current step. Completed jobs leave the panel and stay in Build Monitor.

![The build server list with two jobs running and one queued](images/builds/tray.png)

Open **Start > Programs > System apps > Build Monitor**, or choose **Build Monitor** in [Build server](DEVELOPMENT.md#building-rust-on-another-computer). Either computer can follow a job and **Cancel build**. Each computer keeps its own history of 300 jobs by default. Drag the divider to see more runs or more of the report. The profile remembers the divider position, column widths, sort order and whether to wrap output lines. Build records and their logs stay on the computer.

Running jobs come first, followed by those waiting. **History** scrolls and sorts separately. Its heading counts failures. A selected job stays selected when it finishes and moves to History. **Task and arguments** says what was asked for. A **Test** can still be compiling. **Build tests** means `cargo test --no-run`. **Overview** and **Copy command** give the full command.

![Four running builds and tests, two waiting and the latest failures in History](images/builds/queue.png)

The heading adds up the live **CPU** and **RAM** readings for builds on each computer separately. As in [Task Manager](#task-manager), **100.00%** means one logical processor. Four busy processors can therefore show **400.00%**. Shared pages count in proportion to each process’s share. A dash means that the job is outside the build sandbox, for example while queued. **Unavailable** means a reading is missing or more than three seconds old. A count such as **2 of 3** tells how many jobs contributed to that total.

**Build server** says where your Rust projects are built. **Set up…** or **Change…** opens a wizard. It asks for a remote or a local build server and selects neither. For a remote one, enter its IP address and a one-time code. If this computer is already paired with it, no code is needed. **Turn off** goes back to ordinary Cargo and keeps the pairing.

**The first start of a local build server** downloads its compiler and tools. **General** then says *Getting the build server ready*, shows how much has arrived and says where your projects are built until then. Close the window if you like: the download goes on, and a balloon tells you when the server is ready or why it couldn’t start. **Stop** brings back what you had chosen before. After a failure, **General** says the reason and has **Try again**. Later starts take seconds, and the same place says *The build server is starting*.

The other tabs and **Builds from other computers** show only with the local build server, once it is ready. Choose **Limits** to set the number of simultaneous builds, CPU and memory limits, compiler cache size and number of reports to keep. Choose **Apply** to save them together. Under **Permissions**, select a project that has run here. Network access, hardware virtualization and user file systems are separate choices. They start off and apply to subsequent builds from that computer, across worktrees.

![Build Monitor with a sample test run selected and the time spent at each step](images/builds/overview.png)

Choose a build or a test run. **Overview** shows the command, result, computers, branch and time spent at each step. To find out why a build took longer, choose **Compare** and pick the earlier run under **Compare with**. Check the commands and toolchains before comparing the times. **CPU time** can exceed elapsed time when several processors are busy. **Peak memory** is the largest amount one process used.

- **Transfers** shows the exact bytes, file count and elapsed seconds to the millisecond for **Uploaded** and **Downloaded** separately, including zero transfers. The byte count covers compressed, encrypted file data. Getting dependencies includes choosing versions. The list names the downloads that Cargo reported.
- **Crates** distinguishes what Cargo found up to date from what it built. The compiler cache can still save work on a crate Cargo asks it to build.
- **Timeline** shows which processes ran together. A link fits inside a compilation, and both fit inside the Cargo command. For **Install from a folder**, package builds fit inside a Nix command. Adding those times would count the same work more than once. A dash means the report has no measurement for that column. Older Folder reports show how long each step took, from finding changes to returning files. They have no start times for those steps or times for individual packages.
- **Tests** shows results and times. Choose **Suites** for the totals. Ordinary [Cargo test runs](DEVELOPMENT.md#building-rust-on-another-computer) use nextest for individual times, including parallel runs. A dash means the runner gave no time for that test. A time with `~` measures the gap between the name and the result in the output of a serial run.
- **Output** has the compiler messages and test log, up to 16 MiB per run. **View output** on a failed run leads there.

![The timeline for the same example, with compilers running together before the link and the test](images/builds/timeline.png)

### Task Manager

Task Manager shows what runs and what it uses, and ends what doesn't end by itself. It is the one of Windows 2000. `Ctrl+Shift+Esc` opens it in any case, also over an app in full screen that takes all keys, but not on a locked screen. It is in the Start menu under **Programs**, **System apps**, too, and Search finds it as *taskmgr*.

| Tab | What it shows |
| --- | --- |
| Applications | Every open window. **End task** closes it. The window that you came from is chosen already |
| Processes | Every program with its number, its use of the processors, the time that it had of them, and its memory. A click on a column sorts by it. **View** adds threads and users |
| Performance | How busy each processor was, in green, with the part of the kernel in red. The memory. And **Waiting for**: how much of the last ten seconds some program had to wait, because there wasn't enough for all |
| Startup | What your setup starts when you sign in. **Don't start** takes something out, **Start again** puts it back, and **Add…** has all your apps. A change counts from the next time, and shows in Your changes |
| Problems | What Doma has [noticed](#when-something-is-stuck) by itself, with every reason, what Doma did, and the way back |

**End task** asks the app to close its window, as its close button does. If the window is still there after six seconds and the app hasn't asked anything itself, Task Manager asks whether to end it. An app that [doesn't answer](#an-app-that-doesnt-answer) stands at the top in red, is chosen already, and that question comes at once.

**Processes has only what you have opened:** apps, what they have started, and what runs in Terminal. **Show the system's processes** adds what Doma and the system start by themselves. In the **CPU** column, **100.00%** means one logical processor was busy the whole time between two readings. A program can use several at once and show **200.00%** or more. The numbers below always count everything. **All CPUs** shows how busy the computer was as a whole, from 0% to 100%.

**End process** asks first and says what that means: what isn't saved is lost, there is no sound for a second, or you will be signed out. **Nothing is forbidden,** also not for Doma's own parts and those of the system. The program then has three seconds to end by itself. A right-click also offers to end everything that a program has started, to stop it for now, and its **Properties**: where it is, who started it, its threads and its open files.

The numbers change once a second. **View**, **Update speed** changes that. **While nobody can see the window, because it is minimized or the screen is locked, it reads nothing,** and the graphs have a gap there.

### When something is stuck

An app that hangs often keeps a processor busy, and everything else gets slower and warmer. **Doma notices, lets everything else go first, and says so in a balloon.** It never ends anything by itself.

Doma looks closer once an app has had a processor for a minute. It is **stuck** if one of its threads runs in circles: it never pauses, however little others leave it, reads and writes nothing, and its window doesn't answer for the time it takes to be sure, about a minute and a half in all. Something without a window, such as a page inside of a browser, gets ten minutes.

Then everything else goes first. The app still gets what nobody else wants, so on a computer that has nothing else to do it is as fast as before. **The priority is as before** as soon as the app answers, does something else, or is used by you, and also when you say so. Doma asks the kernel whether that has worked, and tries until it has. That also counts for a watcher that was cut off: the next one puts back what it finds. An app that somebody has given a priority of its own keeps it.

**Problems** in Task Manager shows each sign in words, and what Doma did when. **Never for Firefox** leaves an app alone for good. If **Lower the priority of what is stuck** is off, Doma only says what it sees. The list goes back a week.

**Doma would rather miss something than be wrong.** These are left alone, whatever they do:

- the app that you are using, as long as it answers
- everything that was started in Terminal
- builds, everything with sound, and whatever uses more than one processor or reads and writes
- Doma's own apps. If one of them doesn't answer, [its window says so](#an-app-that-doesnt-answer)

When the memory runs short, a balloon says which app holds the most of it, with what is compressed. Nothing else happens then.

### Ctrl+Alt+Del

`Ctrl+Alt+Del` opens a small box in front of everything, as in Windows 2000: **Lock**, **Sign out…**, **Shut down…**, **Task Manager** and **Cancel**. `Return` opens Task Manager, `Esc` closes the box. **Sign out…** asks first, because it closes all programs, and **Shut down…** has the question of the Start menu. On a locked screen it does nothing.

### Calculator

The calculator of Windows 2000 in its standard view, in the Start menu under **Programs**, **System apps**. It is small on purpose: no scientific view, no units. Search has [the units](#search).

- **It works as people know it.** It goes from left to right, so 2 + 3 × 4 is 20. **=** again repeats the last operation, and **%** is a part of the first number: 200 + 10 % is 220.
- **It is exact.** 0.1 + 0.2 is 0.3, and a third times three is one. Up to 32 digits show. What can't be calculated is said in words, such as *Cannot divide by zero*, and **C** goes on.
- **Every button has its key,** which presses it visibly: the digits and signs, also on the number pad without Num Lock, `Enter` for **=**, `Esc` for **C**, `Delete` for **CE**, `F9` for **+/-**, `R` for **1/x**, `@` for **sqrt**, and `Ctrl` with `L`, `R`, `M` and `P` for the memory. The tooltips say so.
- **The profile remembers** whether digits stand in groups. Calculator forgets the calculation and clears its memory when it closes.

### Minesweeper

The game of Windows 2000, in the Start menu under **Programs**, **Games**. The window is as large as its board, and all pictures in it are Doma's own.

- **The rules are the old ones.** The first click never hits a mine, but it can open a single number. The left button opens, and the right one puts a flag, a question mark and nothing. Both buttons or the middle one on a number open what is around it, once so many flags are there. The clock begins with 1 at the first click and stops at 999.
- **Four sizes:** **Beginner** with 9 × 9 fields and 10 mines, **Intermediate** with 16 × 16 and 40, **Expert** with 30 × 16 and 99, and **Custom** with up to 30 × 24 and 667. A field has 16 units and whole pixels at every scale. Expert fits on a laptop with 1280 × 720 units, too.
- **On a touchpad,** a double-click on a number does what both buttons do.
- **With the keyboard,** the arrows go from field to field, the space bar opens one or what is around a number, and `F` or `Ctrl+Space` marks. `F2` begins a new game. Every field has a name and says what it shows.
- **The profile remembers** the level, the custom board size and mine count, and whether there are question marks. A change of level from another window leaves a game in progress alone until the next game. The best time of each level and the name beside it stay on this computer.
- **It makes no sound.** While nobody can see the window, the time goes on without waking up the computer.

### Solitaire

The game of Windows 2000, in the Start menu under **Programs**, **Games**: a green table with the pack, the open cards beside it, four places for the suits and seven piles.

- **The cards are the main thing to look at.** One has 88 × 124 units and whole pixels at every scale, 132 × 186 at 150%. All of them are Doma's own drawings, in the colors of the logo: the jacks hold tools to build a house, the queens flowers, the kings a sword, a scepter, an axe and a key. **Deck…** has eight backs, among them the houses, the lake and a cat in its window.
- **A long pile gets closer together.** Of an open card, 27 units show below the next one, its number and its suit. That becomes less until only its number shows, in 17 units. So the longest pile there can be fits into the smallest window. In a wider window, there is more room between the piles.
- **The mouse** drags one card or several, and what is below them shows where they would land. Any other place gives them back. A double-click sends a card to its suit, and a right-click all that can go. A click turns over a closed card, as it did then.
- **With the keyboard,** the arrows go from card to card, further up in a pile to take more of them. The space bar draws, turns over, takes and puts down, `Esc` puts back, and `Return` sends a card to its suit. `F2` deals.
- **Points and time are the old ones.** **Options…** has one card or three, **Standard**, **Vegas** or **None**, a timed game and the status bar. The rules for them are in `apps/solitaire/src/game.rs`, with where they come from. The time begins with the first move.
- **Undo goes back to the deal,** step by step. It was a single step then.
- **After a win, the cards jump** from their places, the kings first, and bounce over the table. Each one leaves its trail, until a click ends it or all are gone. Only what moves is drawn.
- **The profile remembers** the deck and the options. The game stays on this computer, with the rules needed to play it back. If the profile changes during a game, the new rules apply at the next deal. While nobody can see the window, the time goes on without waking up the computer.

### Mail

Open **Start > Programs > System apps > Mail**, or type *Mail* in Search. Each Gmail address has its own inbox. Choose the address above the list. The newest messages come first, 50 at a time. **Show older messages** extends the list. Mail checks for new messages when it opens, when you switch accounts and every five minutes. It also listens for changes from Gmail. **Refresh** (`F5`) checks again. New mail leaves the message you're reading open.

![Mail with a sample inbox on the left and the selected message still unread on the right](images/mail/inbox.png)

**Search** (`Ctrl+F`) looks through mail saved on this computer. **All Mail** includes the selected account's inbox, sent mail and archived messages. Choose **Inbox** to narrow the search. Drafts, Spam, Trash and attachments stay out. Results appear as you type, newest first. Use the up and down arrows to read them. **Clear** or `Esc` returns to the message and place you left in the inbox. Changing accounts clears the search.

![Mail showing eight results for messages from Vera that mention a train. The status bar says how many messages can be searched offline.](images/mail/search.png)

Type words from the sender, recipients, subject or message, including text inside formatted mail. A message must contain all the words. They can be in different places. Mail also finds the beginnings of words and allows small spelling mistakes. Use `"train"` for the exact word, or `"early train"` for two words together. Capital letters make no difference.

With `from:maya@example.org "early train"`, the address must match the sender and the phrase can be anywhere. Use `to:` for recipients including Cc, `cc:` for Cc alone and `subject:` for the subject. You can combine them, as in `to:alex subject:"train tickets"`.

The first time you open an account, Mail needs a connection to get the text. The status bar shows how much you can search so far. Mail picks up where it left off after a break. You can search and read the saved text offline. Opening a result leaves it unread and downloads no pictures.

**Message details.** The grey header shows the sender's address, the time received, the visible recipients and the subject. If there are attachments, choose a name and select **Open**. Mail can open ordinary pictures, plain text and PDF files when a suitable viewer is installed. Open other attachments in Gmail.

**Reading formatted mail.** Mail shows headings, emphasis, lists, quotes and other supported formatting as soon as you open a message. Links show the words or picture the sender chose. **Message > Show plain text** returns to selectable text. If the sender supplied only HTML, the plain text includes web addresses you can copy. If the isolated drawing process fails, Mail leaves the plain text in place.

**Get pictures…** appears in a yellow strip when a message has external pictures it can load. Click it to see which sites would receive a request. **Cancel** closes this list without contacting any of them. **Load pictures** starts the download. The initial choice is **Only this message**. To remember the exact sender for this account, choose **Always for** before loading. Clear the check mark in **Message > Always get pictures from** to stop.

The strip shows progress and **Cancel** stops the remaining requests. Pictures appear as they arrive. **Try again** requests only the pictures that failed. Once all the pictures have arrived, the strip goes away. None of this marks the message as read.

When you return to the same message, Mail shows saved pictures without contacting those sites again, even after a restart or while offline. **Only this message** grants no further downloads. If any pictures are missing or have expired, **Get pictures…** lists just the sites still needed. A sender you chose under **Always for** can still load missing pictures automatically.

**Adding an account.** The first time, Mail asks for your email address. For another account, choose **File > Add account…**.

- Turn on 2-Step Verification in your Google Account. Choose **Create an app password** in Mail. On [Google's page](https://myaccount.google.com/apppasswords), make one for Mail and paste the 16 characters into **Google app password**. Spaces are fine. Keep your ordinary Google password out of Mail.
- If you've already set up [browser sign-in](SECURITY.md#mail), **Use Google in the browser** lets you use that instead.
- If you changed your Google password, make a fresh app password and choose **File > Sign in again…**. Some work and school accounts and some security settings [don't allow app passwords](https://support.google.com/accounts/answer/185833?hl=en).

**Reading.** A bold subject means unread. Looking at a message, even for a long time, leaves it unread. Choose **Mark as read** (`Ctrl+Q`) when you're done. **Spam** and **Trash** (`Delete` for Trash) move it out of the inbox in Gmail. **Undo Spam** or **Undo Trash** (`Ctrl+Z`) in the status bar brings back the last message moved before you switch accounts or close Mail.

**Reply** (`Ctrl+R`) uses the account that received the message. The arrow beside it offers **Reply all** (`Ctrl+Shift+R`), which includes the other visible recipients. Check **To** and **Cc**, especially on a mailing list. You can change either line. Separate addresses with commas. **Send** (`Ctrl+Enter`) marks the original as read once Gmail accepts the reply. If the connection broke during sending and Mail couldn't tell you whether it went through, check **Sent** in Gmail before trying again.

**Finish later.** Close the reply. Mail saves your changes here and in Gmail Drafts. On the other computer, choose the same account, open the message and choose **Reply**. The saved addresses and text come back together. If you edited both copies, Mail shows them side by side so you can choose which one to keep. An incomplete address stays on this computer until you finish it.

If you're offline, you can keep writing. Open the reply again when you're connected. Before you choose **File > Remove account…**, make sure any drafts you want have reached Gmail. Removing the account leaves Gmail alone and discards any drafts saved only here.

**Sender logos.** Choose **View > Sender logos…** and turn on **Look up sender logos automatically** for the current account. It starts off. Mail looks up [the main domain](SECURITY.md#mail) for companies visible in the Inbox. A colored initial stands for a person. If Mail has no logo or initial, it shows an envelope of the same size. A bold subject still means unread.

### Notepad

The Notepad of Windows 2000, for a shopping list, a letter, or `doma.toml`. It is in the Start menu under **Programs**, **System apps**, Search finds it as *text editor*, too, and it opens every file with plain text unless you have chosen another app for them.

- **One window for each file.** No tabs, no line numbers, no colors for code. Whoever writes programs installs an editor for that. Opening a file that is open already shows its window.
- **A file stays as it is.** Its encoding, its line ends, its rights, its owner and the links to it stay. The status bar says which line you are in, how lines end and what the encoding is. Old encodings are guessed, and **View > Read again as** corrects a wrong guess. **Save as** has both to choose from.
- **Nothing broken is ever saved.** A picture or a program says that it isn't a text, before anything shows. It can be looked at and not changed. If an encoding doesn't have one of your letters, Notepad names the letter and offers Unicode.
- **No word gets lost.** The new text is written beside the old one and takes its place only when all of it is on the disk, so a full disk or a pulled USB stick leaves the old text. If another program has changed the file meanwhile, Notepad asks before it replaces that. Closing asks with **Save**, **Don't save** and **Cancel**.
- **What isn't saved outlives an update, a crash, a sign-out and a restart.** A second after you type, it is in a draft in Doma's own state, which no restart erases. The next time you open Notepad, it is there again, with the cursor where it was. While something isn't saved, shutting down says so first.
- **Large files work.** A letter takes no longer in 100 MB than in a note. Above 256 MB or 20 million lines, Notepad says that it can't open the file. A line with more than 8,000 letters goes on in the next row, as in Windows 2000, even if long lines aren't wrapped.
- **Few things to choose,** and all of them are in the menu **View**: whether long lines are wrapped, letters of one width, their size, and the status bar.

The keys are those of the menus, with `Alt`. The same letters work with `Ctrl`, because many hands know them from other systems. The cursor doesn't blink, so nothing wakes up at rest. **Print…** opens [the print window](#the-print-window).

### Snipping Tool

**Snipping Tool** is under **Programs**, **System apps**. Choose **Area**, **Window** or **Full screen**, then **New**. The tool goes away first. With a delay of 3, 5 or 10 seconds there is time to open a menu. For a window, choose its title before the delay starts.

- **Area** freezes the desktop. Drag a rectangle and adjust its edges or corners. `Ctrl+C` copies the selected pixels as a PNG and ends the selection. With no area selected, the clipboard stays as it was. **Enter** opens the selection for marking, **Esc** cancels. The arrow beside **New** offers the last area again as long as the displays have stayed in place.
- **Arrow**, **Text**, **Pen** and **Box** draw in the chosen color. **More** mixes another one. Click a label with **Text** to change it. **Erase** removes a mark and **Undo** takes back the last change.
- **Copy** puts the marked picture on the clipboard. **Save** writes a PNG. Only the selected part goes with it.

### Paint

Paint of Windows 2000, in the Start menu under **Programs**, **System apps**. It is made for one thing first: **press `Print`, draw a red circle around what matters, and send it.**

1. `Print` takes the picture and says so in a balloon.
2. A click on the balloon, or on its button **Edit**, opens the picture in Paint. All of it shows, and the red ellipse is chosen already, with a line that is wide enough for this picture. Whoever marks something with another tool or color finds that one there the next time.
3. One pull draws the ellipse.
4. `Ctrl+C` copies the whole picture, or what is selected, for Firefox and any other app.

**Crop** (`Ctrl+Shift+X`) leaves only what was selected before. `Ctrl+V` in a new picture makes it exactly as large as what is pasted.

```text
┌──────────────────────────────────────────────────────────────┐
│ Screen 2026-12-27 10.41.07.png - Paint                 _ □ × │
├──────────────────────────────────────────────────────────────┤
│ File  Edit  View  Image  Colors  Help                        │
│ ┌──┬──┐ ┌──────────────────────────────────────────────────┐ │
│ │  │  │ │                                                  │ │
│ │ 16  │ │                                                  │ │
│ │tools│ │        the picture, with grips to make it larger │ │
│ │  │  │ │                                                  │ │
│ ├──┴──┤ │                                                  │ │
│ │sizes│ │                                                  │ │
│ └─────┘ └──────────────────────────────────────────────────┘ │
│ [■□] ■■■■■■■■■■■■■■  two rows of colors                       │
│ Pull an ellipse. Shift makes a circle.  │ 512, 300 │ 1920 × 1080 │
└──────────────────────────────────────────────────────────────┘
```

- **The tools are the sixteen of Windows 2000:** free-form select, select, eraser, fill, pick color, magnifier, pencil, brush, spray can, text, line, curve, rectangle, polygon, ellipse and rounded rectangle. What can be set for one is below them. The left button draws with the one color and the right button with the other. `Shift` keeps lines straight and makes circles and squares.
- **The pencil draws pixels, everything else is smooth.** A jagged ellipse on a picture of a screen looks like a mistake, and a pencil with soft edges is no pencil. Boxes are sharp anyway, because they lie on whole pixels. The bucket fills up to a smooth line without leaving a pale rim.
- **A quick circle is round,** also when the touchpad says only ten times where the finger is: the line goes through all those places in a curve.
- **Undo goes back through everything** as long as there is memory for it, 256 MB, and not only three steps.
- **100% is one pixel of the picture for one of the display,** whatever its scale is, so that a picture of the screen looks like the screen. A larger one is opened so that all of it shows. `Ctrl` with the wheel comes closer to what is below the pointer.
- **Files are never lost.** Paint opens and writes PNG, JPEG and BMP. The new file is written beside the old one and takes its place when it is complete. Closing asks whether to save, and the desktop asks before it shuts down while something isn't saved. What is transparent stays so in a PNG, and Paint says before that the others can't keep it. A picture with more than 80 million pixels isn't opened, and Paint says so.
- **What isn't saved outlives an update, a crash, a sign-out and a restart,** as in [Notepad](#notepad). Two seconds after the last change, the picture is in a draft in Doma's own state. The next time you open Paint, it is there again, without the steps back.
- **What was copied stays on the clipboard** after the window is closed, until something else is copied.
- **It remembers** the tools with their sizes, and the colors. A double-click on one of the 28 changes it.

**Print…** opens [the print window](#the-print-window). Left out on purpose: layers, filters, slanting, and setting a wallpaper, which Control Panel does. Text has the two weights of Doma's own font. Picture Viewer stays the app that a double-click on a picture opens. Paint is under **Open with**.

### Picture Viewer

A double-click on a picture in Explorer opens it here. It is the Picture and Fax Viewer of Windows XP: the picture, and one row of buttons below it. There is no menu bar and no library, and nothing is changed or saved unless you say so.

- **The other pictures of the folder are one key away,** with the arrow keys or the first two buttons, in the order in which Explorer shows them. After the last comes the first. If you select several pictures in Explorer and open them, only those are there.
- **It opens with all of the picture.** The wheel, two fingers that move apart, `+` and `-` make it larger or smaller, at the pointer. Then the mouse or two fingers move it. **Actual size** and a double-click show one pixel of the picture on one of the display.
- **Slide show** covers the display and goes on every five seconds, and the display stays on meanwhile. `F11` is the same without going on by itself. `Esc` leads back.
- **A turn is for looking,** and it is remembered until the viewer closes. **Save turned** in the right-click menu writes it into the file, for JPEG photos. It only changes the note that says how the camera was held, so the photo loses nothing.
- **Delete** moves the picture to the Trash and shows the next one.
- **The right-click menu** also has **Print…**, which opens [the print window](#the-print-window) and is a button, too, **Copy**, **Open with**, **Set as wallpaper**, **Open its folder** and **Properties**.

It shows JPEG, PNG, GIF and WebP, also those that move, BMP, TIFF, ICO, SVG, AVIF, HEIC and JPEG XL. Of the others, such as the raw files of cameras, it says that Doma can't show this kind of picture yet. PDFs and films open in other apps.

### Terminal

A shell in a window, for people who work with commands every day and for those who paste one once a year. It is in the Start menu under **Programs**, **System apps**, beside it as a small icon, and Search finds it as *console* and *cmd*, too. Explorer opens it in the present folder, and apps that need a terminal open in it.

- **It is calm.** Black on white, as every other window, or light on black. There is a menu bar, the text and nothing else. Tabs show once there are two.
- **A tab is called after what runs in it,** and otherwise after its folder. A new one begins in the folder of the present one. One where something rang has a mark, and so has the button in the taskbar. Nothing makes a sound.
- **A tab with root is red.** Its name is **root**, or **root: systemctl** for one command, with a red mark before it, and a red line goes across the window while it is in front. A tab that is on another computer over `ssh`, `mosh` or `et` has a blue mark, and is called what you typed, such as `server` or `root@server`. The marks have a sign in them, too, a `#` and an arrow, for whoever can't tell the colors apart. In a window without tabs, the mark and the name are at the end of the menu bar. The title has the name as well, and so the taskbar. The line takes the place of the edge, so that nothing moves when `sudo` begins or ends. [Security](SECURITY.md#root-and-other-computers-in-terminal) says how Terminal knows. ([Proposed](DECISIONS.md#filled-in-by-these-docs): the signs, and everything about a window without tabs)
- **It asks before something is lost.** Closing a tab or a window in which a program runs says which one. At an empty prompt, it just closes. Pasting several lines asks first if the program would run each of them at once.
- **It asks before a paste that runs something from the internet,** such as `curl … | sh`, a download that is started two lines later, or a command that is hidden in `base64`. The window shows the command and the computer that it loads from. If that name only looks like a known one, it says so and marks the letter: `exаmple.com` with a Russian `а`, or `exarnple.com`. **Open the script** loads it as a text into Notepad, runs nothing and leaves the question open. **Paste** and **Cancel** are beside it. There is never a second question about its lines. It only comes where a shell gets the text. Vim and Claude Code take a paste as a text, so there it goes in without a question.
- **What nobody can see is left out of every paste:** letters without a width, those that turn words around, *tags*, and keys that a terminal would act on. Joined emoji, and words in Arabic, Hebrew or Hindi that need such a letter, stay whole. If there was no question that says how many were left out, a small sign in the lower right corner does, until the next key.
- **A program that fails can still be read.** If Terminal was opened for one program and that ends with an error, the window stays until you press `Return`.
- **Links show where they lead.** With `Ctrl`, a click opens an address or a file, and the pointer shows the true address before that. Only web pages, mail and files open, a file never runs, and words that look like another address than the one behind them are no link. Letters of another script in the name of a computer show as computers write them, because `аpple.com` with a Russian `а` looks like `apple.com`.
- **What a program writes is never trusted.** It can put something on the clipboard and never read it, and nothing that it writes runs a command.
- **The keys are those of other terminals.** `Ctrl+Shift` goes with the letters that people know from other apps: `C`, `V`, `F`, `T`, `W`. `Ctrl+C` stops the program, as always. `Alt` with a letter belongs to the program, so the menus open with `Alt` alone. With `Shift`, the mouse selects also where a program wants it for itself, and with `Alt` it selects a block.
- **Paste** or `Ctrl+Shift+V` with only a PNG picture on the clipboard puts its file name with the full path into the tab, without pressing `Return`. A program such as Codex can take it as an attachment. All Terminal windows share a private folder for these copies, up to 32 MiB each and 128 MiB in all. The copies stay until the system clears your runtime folder after your last session ends. When there is text too, Paste takes the text. `Ctrl+V` still belongs to the program.
- **Seven settings,** under **View > Settings**: the colors, the size of the letters, the shape of the cursor, whether it blinks, how many lines stay, whether a risky paste asks, and the marks for root and other computers. All windows follow the [profile](PROFILES.md#settings-in-domas-apps). A cursor that blinks stops after ten seconds without anything new, because each blink wakes up the computer.

Whoever likes another terminal better installs it and names its desktop file in `~/.config/xdg-terminals.list`. Explorer and apps use that one then.

### Before the start

When the computer is turned on, a quiet picture shows for one second: the dialog of the unlock screen with the three houses at night, **Starting Doma**, and **Press Space for other versions.** Then Doma starts. The unlock screen has the same dialog at the same place and in the same size, so nothing jumps.

`Space` opens the versions, below the houses. Each commit is one, with its system, its apps and its settings. It has its name from [History](#history), its day and its time. The third column says **Started last**, **New**, **Didn’t start yet** or **Didn’t start**. Changes that aren't committed have one line of their own, at the top: **Not committed yet**. Whoever chooses a version finds all of it after signing in. An earlier one is a visit, as in History. *Your files stay as they are.* stands below the list. [Some versions](ARCHITECTURE.md#from-the-menu-before-the-start) can't be started from here, only visited in History. The arrow keys choose, `Return` starts, and `Esc` goes on as if nobody had come. **Other systems** leads to the plain list of systemd-boot, and **Firmware settings** to those of the computer.

If the last start went wrong, the menu opens by itself and says so: *“System update” didn’t start.* After ten seconds it goes on by itself with the version that systemd-boot would take, so nobody has to be there. A version that didn’t start stays in the list, and only starts if somebody chooses it.

There are no pointer and no other languages before the start, and letters of scripts such as Japanese are missing. Three dots stand for a word that can't be shown.

### Unlocking the disk

If the disk is encrypted, Doma asks for its passphrase before anything else runs. The screen is the blue of the desktop, with a dialog at the place where you sign in a moment later. In its banner it is night, and the three houses of the logo are dark. A light goes on with each letter you type. The right passphrase brings the day, and a thin line moves until Doma has started.

Below **Starting Doma** is a line about what goes on right now, such as **Clearing temporary files** or **Preparing the network**. Each stays long enough to be read, so in a quick start some are left out, and the last one is always true. After five seconds, the line also counts them, and if everything waits for something that has no words here, it says what the system calls it. While the computer goes down, the same line is below **Shutting down**.

There is no mouse yet, so there are no buttons, and `Return` is enough. The dialog names the keyboard layout, because the wrong one is a common reason for a passphrase that doesn't fit. `Esc` shows the messages of the system instead.

### Signing in, the lock screen and the first start

One dialog in the middle of the screen signs you in: your name, your password, the computer and the keyboard layout, with **Restart** and **Shut down** beside it. If you have chosen [a picture](#users-and-passwords), it stands beside your name. If there are several layouts, a click on it goes on to the next. A balloon at the field says when the password was wrong or Caps Lock is on, and typing goes on meanwhile. Around the dialog is nothing but the blue of the desktop, from the unlock screen on. There is only one desktop, so nothing asks which session to start.

**No display goes dark from the unlock screen until the computer is off.** Each picture stays until the next one is complete: the dialog until the desktop is there with its wallpaper and its taskbar, and the desktop until the screen for going down is there. `Ctrl+Alt+F1` to `Ctrl+Alt+F6` lead to a sign-in in text, and `Ctrl+Alt+F7` leads back. The first picture, the menu of versions, disk unlock and sign-in use the scale of Main when it fits. The firmware decides where it can show the menu. Before sign-in, a new choice takes effect once the system has been prepared and restarted.

The lock screen is the same dialog. It says that this computer is locked, by whom, and what time it is. It covers the session until you sign in again, even if the lock screen itself crashes. Around it is the picture of the [screen saver](#when-nobody-is-there), and that lies over everything when nobody has been there for some minutes. A key that takes it away takes everything along that is typed in one go after it, so a password that somebody types without looking reaches no app.

- **Whoever locks the computer is leaving.** So `Super+L`, **Lock** and **Lock now** show the picture and not the dialog. Nobody who walks past reads a name.
- **Any key or the mouse brings the dialog at once,** and nothing fades. A letter is the first one of the password already. The space bar, `Return` and `Esc` only bring the dialog. After a click on **Lock** or **Preview**, the mouse has to move a little further than a hand that lets go of it.
- **`Esc`, or 30 seconds without a key or the mouse,** bring the picture back. What was typed is forgotten, also if no picture is chosen, and the field for the password has the keyboard again.
- **After sleep the dialog is there straight away,** because somebody has opened the lid.
- **Several displays** all have the picture, and the one with the keyboard has the dialog. When displays come or go, the dialog moves to one that is there, with what is typed so far.

If the computer has no profile yet, a small window, **Getting started**, offers two choices when you first sign in: **Start fresh**, or **Get your setup back** [from your private repository](INSTALLER.md#getting-everything-back). At its left it lists the steps, with a tick at those that are done. The [installer](INSTALLER.md) is a wizard, with **Back**, **Next** and **Cancel**.

## Before anything risky

| Action | Doma shows first | If you do nothing |
| --- | --- | --- |
| Move a display | The new layout, with a countdown | The previous layout returns |
| Install an app | That it needs a build, for [the few that do](#software) | Nothing is installed |
| Open an app for the first time | [What it may do](APP_ISOLATION.md#the-first-start-of-an-app), filled in with careful answers | Nothing of it runs |
| Open a downloaded app | [What it is, and whether it gets into the profile](#install-an-app) | Nothing is installed |
| Give an app a file of yours | [Which app, and which file](#a-question-about-an-app) | After 5 minutes, the app gets a no for this one time |
| Remove an app | Which shortcuts go with it, and that your files stay | It stays |
| Activate a new version of the system | What will change, and whether it needs a restart | It waits in Your changes |
| Discard a change | Which one, and what it goes back to | It stays in Your changes |
| Restart | What is new, temporary and will be erased, but [nothing that apps make again](PROFILES.md#what-is-kept-without-an-entry). **Keep after restart** and **Don't warn again** are right there | Nothing restarts |
| Go to another version | What would change, and whether it needs a restart | You stay where you are |
| Get changes from your repository | What would change here | Nothing changes |
| Get your setup back | Where it comes from and what is in it, with what could do harm first | Nothing changes |
| Install Doma | The destination disk and the partition plan | No disk is touched |

## Words on screen

| Doma says | It means | Doma doesn't say |
| --- | --- | --- |
| Restart | Start the computer again | Reboot, boot |
| Keep after restart | Add a rule to the profile for this file or folder | Persist, bind mount |
| Temporary, Erased | Won't survive the next restart | Ephemeral, impermanent |
| Don't warn again | It may go at every restart, and Doma doesn't ask about it any more | Ignore, dismiss |
| Include in repository | Put the file into your repository. It is there again after a new installation | Track, stage |
| Encrypted, Encrypt contents | Nobody else can read it, not even the Git host | Vault, sealed |
| Not active yet | In the profile but not in the running system | Dirty, pending switch |
| Version | A commit, with its system, its apps and its settings | Revision, generation, derivation |
| Downloading, Getting Blender ready | An app is on its way, and comes by itself | Realising, substituting, app set |
| Go to this version | Put that version in place. Nothing is deleted | Roll back, check out |
| Exit node | The device through which everything goes to the internet. It is the name that Tailscale and its other apps have for it, so it stays | Gateway, VPN server |
| App Permissions, may, allow | What an app from outside Doma can reach | Privileges, portals, policy |
| Protected files, refused | What only some programs may open, and what happened to another one that tried | Access control, denied, blocked |
| Isolated | An app that has to ask for what is yours | Sandboxed, jailed, confined |
| Open in Explorer | The folder opens, with this file selected | Open file location, reveal |
| Program | The file that starts an app | Executable, binary, target |
| Devices at home | Whatever is in the same network as the computer | LAN, local network |
| Get changes | Fetch what is new in your repository, and put it together with what is here | Pull, merge, rebase |
| Commit, Push | What they mean in Git. They're in the slogan, so they stay | Sync, save to cloud |

**These words came with the [app layer](ARCHITECTURE.md#the-app-layer), and the owner hasn't decided about them yet.** Most of them were in Doma before, at another place:

| Words | Where |
| --- | --- |
| *Downloading*, *Being removed* | Software and **Your changes**, at an app |
| *Getting Blender ready*, *Taking Krita out*, *Getting your apps ready*, *Taking 2 apps out* | Beside the bar in Software, and at the first sign in the tray |
| *Your files stay as they are.* It was *Only the system changes. Your files stay as they are.* | The menu before the start |
| *Doma couldn't go to "Add Blender", which was chosen before the start.* *Doma couldn't return from the earlier version.* The reason follows, such as *It took too long.* | The first sign in the tray and **Your changes**, after signing in |
| *The download broke off. The setup is in your profile already, but its apps are still missing.* The same with *The disk is full.* | **Restore** |
| A program *wants to install Krita*, *to remove Krita*, *to install apps*, *to remove apps*, *to install and remove apps*, *to take back what you have answered about an app*, *to let apps do more than now* | The confirmation prompt |

**These came with [1Password](DOMA_KEYS.md#the-same-as-1password).** The owner saw their windows in pictures on 31 December 2026 and left them as they are:

| Words | Where |
| --- | --- |
| *Always the same as 1Password*, **Turn on**, *Sign in without the app…*, *Use a service account…* | The first page. No page says *sync* |
| *This happens when you click Start*, *1 is newer here, and 1Password gets that*, *1 is newer here, and 1Password keeps what it has for now* | Before the first time |
| *Both are the same*, *1 entry is different*, *Something waits for you*, *1Password isn’t open*, **Look now**, **Use this one…** after a sign-in to another account, **Turn off…** | **General** |
| *Is this right?* **Go on**, **Not now** | Many at once |
| *Same as 1Password, 14:05*, *1 differs from 1Password*, *Looking in 1Password...*, *3 changes wait for the network*, *1Password needs you* | The status bar. The last one is also the balloon |
| *Looking in 1Password...*, *From 1Password:*, *Nothing new in 1Password*, *sam, shared in Family*, *sam: no password, maybe a passkey on your phone* | The list in Firefox |
| *It works on your computers and not on your phone.* | The window that makes a passkey |
| *Deleted in 1Password*, *Changed only here*, *Only a passkey, and that stays here*, *2 are different in 1Password*, *There are 2 logins for the same account* | **To look at** and **Differences** |

**These came with [app isolation](APP_ISOLATION.md), and the owner hasn't seen them yet.** The words in the windows that he chose aren't among them:

| Words | Where |
| --- | --- |
| *Blender wants to use the internet. It is trying to reach extensions.blender.org.* **Only this address**, **All of blender.org**, **All of the internet**. *It uses a number instead of a name, so Doma can't say whose address that is.* | The question for an address |
| *Kdenlive wants to use a device at home.* **Only this device**, **All devices at home** | The question for a device |
| *GIMP wants to look into Pictures.* *GIMP wants to change sea.png in Pictures.* *Everything of yours is in there. To allow it, open GIMP's properties.* | The question for a folder, for changing a file, and for all of Home |
| *It is one of your apps. Started by Kdenlive, it can reach only what Kdenlive can.* | The question for a program from outside |
| *Telegram wants to open a page in Firefox.* *The address can carry words from Telegram to doma.example.* *GIMP gets it from Telegram.* **Open**, **Don't open** | The question for a link or a file |
| *OBS Studio wants to use the camera.* *Audacity wants to use the microphone.* *KeePassXC wants to read the clipboard. What you copy in other apps is in there.* **Allow**, **Don't allow** | The other questions |
| **Always allow OBS Studio to record the screen** | The window that chooses what an app sees |
| **No app may use the camera**, **No app may use the microphone**, *Not isolated* | **App Permissions**. The last one also in the properties of a folder |
| *What Blender may do: ~/Pictures Read*, *What no app may do: Camera Off* | A change of answers in **Your changes** and **History**. The name of a version ends before the colon |
| *The next time it opens, Doma asks what it may do.* *Firefox isn't isolated, so it may do everything. To isolate it, choose Don't allow everything.* *Steam is a part of the system, so it can't be isolated and may do everything.* | The tab **General** |
| *The next time it opens, Doma asks what it may do. Firefox then starts with a home folder of its own, which is empty at first. What it has kept so far stays in yours, and comes back if you choose Allow everything.* | The same, before **Don't allow everything** counts |
| *Zoom can still use the camera.* *It was opened before you turned the camera off. Close it to end that.* | The balloon after **No app may use the camera** |
| *New version from Flathub.* *Flathub didn't answer, so there may be newer versions of its apps.* *Flathub doesn't have Clocks any more, so it gets no new versions.* | Doma Update |
| *Krita has to start again before all of this counts. What you haven't saved in there is lost if you restart Krita now.* **Restart now**, **Later** | After a change that a running app doesn't feel yet |
| *Krita couldn't read Documents.* *You said no on Monday. Click here to change that.* | The balloon about an old no |
| *Firefox (downloaded)*, *Firefox (from Flathub)* | The name of a stranger in each question |
| *Flathub*, *A file*. *Asking Flathub for Clocks*, *Getting the program for apps from Flathub. This happens only once* | Software |
| *Getting what downloaded apps need. This happens only once* | **Install an App**, while it installs the first one |
| *Install ZCode?* *Version 4.2.4, from ZCode-4.2.4-linux-x64.deb* *Add ZCode to my profile, for my other computers* **Install** | **Install an App** |
| *Comparing it with your file…* *The same file is there.* *Paste the address that you downloaded it from.* *It has to begin with https:// and can't have a name or a password in it.* **Try again** | Below the address |
| *Update ZCode?* *You have version 4.2.4. This file is version 4.3.0.* *This is another site. Until now it came from z.ai, and this is example.org.* **Update** | The same for an app that is there already |
| *You have ZCode already* *Version 4.2.4 came from exactly this file.* **Open**, **Add** | The same for a file that is installed already |
| *Vial (VM)* | The title of a window out of the VM |
| *Unpacking it for the VM…* *free.AppImage didn't open in a VM.* *It ended right after its start. It may need something that the VM doesn't have, such as the internet.* | The balloons of **Open in VM** |
| *Your files stay. Its settings go with it, and so does Doma's copy of free.AppImage.* | **Remove**, for an app from a file |

## A name for every control

Every control has a stable ID, a role and a readable name. Tests and agents find it by these, and a screen reader can use the same information. IDs start with the app: `explorer.keep-after-restart` is the menu item, and `explorer.persistence` is the status of the selected folder. [Testing](TESTING.md#virtual-screens) shows them in use.
