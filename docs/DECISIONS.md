# Decisions

What is still open, what is settled, and what these docs filled in.

## Open

New questions go here, with a recommendation and the milestone that needs an answer.

| Question | Recommendation | Needed for |
| --- | --- | --- |
| Does something of Doma's own replace NixOS? | Decide it after the first three steps to [fast changes](FAST_CHANGES.md#4-does-doma-still-need-nixos). If no reason on that list holds by then, keep NixOS | The end of [M12](ROADMAP.md#m12-one-system-for-everybody) |
| Four questions about getting rid of C: what the tests may need, encryption without an audit, fingerprint readers and security keys, and code of Doma's own for touchpads | [One for each](PURE_RUST.md#open) | Steps 2, 3, 5 and 8 of [a plan for later](PURE_RUST.md#the-steps). No milestone yet |

## Settled

### The product

| Decision | More |
| --- | --- |
| **The owner approved the look of an office PC of 2000 on 26 December 2026.** It replaces an earlier design. What Doma does stays the same, and how it looks and handles is new. The mock-up that showed it is gone, because the repository has no JavaScript: Doma itself is the picture now | [The approved design](../design/README.md), [Design](DESIGN.md#the-approved-design) |
| The logo is a street of three houses, blue, yellow and red. The owner chose it on 25 December 2026. Read in Russian, *Doma* means "houses" | [Design](DESIGN.md#the-look) |
| **The owner has the last word.** Doma starts with safe settings, and then does what its owner decides | [Vision](VISION.md#what-we-hold-to) |
| **Each shared window has a red outline and a strip of its own** with the name of the app that sees it and a button to stop sharing. For a whole display, the strip stays at the top. The owner chose 18AI on 28 December 2026 | [Design](DESIGN.md#sharing-a-window-or-display) |
| **Doma never advertises or suggests an app.** Search finds only what is installed, Software recommends nothing, and a file that nothing opens gets a plain answer without the name of an app. The owner decided it on 27 December 2026 | [Search](DESIGN.md#search) |
| Doma OS is one system with a desktop environment of its own, on NixOS. Other desktops, apps tied to them and other distributions aren't supported or tested, and Doma can't be added to an existing NixOS installation | [Vision](VISION.md#what-doma-leaves-out) |
| **Doma is for one person, with everything about their computer in one private repository,** to go back, to restore and to keep. It has no way to share a setup, to open somebody else's or to try one. The owner took all of that out on 28 December 2026: Doma is for personal use, so that you can push everything and restore it, as backup and versions, and not for sharing | [Vision](VISION.md), [Installer](INSTALLER.md#getting-everything-back) |
| Doma has to be fast and light: next to no CPU at rest, every frame on time and little memory. Budgets are tested like everything else | [Performance](PERFORMANCE.md) |
| One person per computer, for now | [Vision](VISION.md#who-it-is-for) |
| **Only Rust, only compiled programs.** No JavaScript, TypeScript or Python in the repository, also not in tests, tools and mock-ups. The owner decided it on 26 December 2026. The owner allowed one exception on 30 December 2026: the Firefox add-on of [Doma Keys](SECURITY_OPTIONS.md#f-doma-keys), once it is built | [Rules](../AGENTS.md#rules-of-the-owner) |
| **Getting rid of C is the goal,** and a plan for later: pure Rust everywhere, and ideally only rustup to build this repository. The owner decided it on 28 December 2026. How, in what order and what stays C is proposed | [Pure Rust](PURE_RUST.md) |
| Doma is released under the MIT License | [LICENSE](../LICENSE) |
| **Prepare a planned release on this PC only.** Prepare the screenshots and files and run permitted checks locally. Until the owner asks for the release, create no GitHub draft, upload no release archive and create no tag. Keep pushing main with its finished programs. A change to the version or commit makes the preparation out of date. Required release checks must pass on the exact commit before publishing. The owner chose this on 29 December 2026 | [Release pages](DEVELOPMENT.md#release-pages) |
| **Every agent needs the owner's explicit permission for a full test suite or any VM testing.** This includes tests started by scripts and automation. A request to prepare or publish a release grants neither permission. Run named non-VM checks and report required checks that remain pending. The owner decided this on 30 December 2026 | [Rules](../AGENTS.md#rules-of-the-owner), [Testing](TESTING.md#what-gets-tested) |
| **From 0.2.7 on, only `x.y.0` gets a new installer.** Patches reach people through Doma Update. Skip the installer files even in local preparation. The last installer for 0.2.x is 0.2.6. Leave earlier pages and files intact. The owner chose 15B on 30 December 2026 | [Release pages](DEVELOPMENT.md#release-pages), [Installer](INSTALLER.md) |
| **Use the warm Cargo build for the whole system.** The owner extended the Calculator and Mail trial to main, every release, every patch and Folder on 30 December 2026. Use the selected Doma Build server without LTO. Keep the LLVM and Cranelift choices for each package and the selected linker, including mold. Nix assembles the checked programs. Keep earlier releases installable, upload only changed archives and attach the complete list from the tag as `programs.json`. Aim for five minutes with a warm build | [Finished programs](DEVELOPMENT.md#finished-programs), [Architecture](ARCHITECTURE.md#finished-programs) |
| **17D applied to the canceled 0.2.7 release only.** On 30 December 2026 the owner requested no focused checks, no full suite and no VM tests for that attempt, then stopped it. Do not resume it. This grants no permission for another release or for tests | [Release rules](../AGENTS.md#rules-of-the-owner) |

### The desktop

| Decision | More |
| --- | --- |
| One look, no dark mode, and no custom themes, docks or panels | [Design](DESIGN.md#the-look) |
| **Every window stands alone.** No stacked or grouped windows, and no workspaces. The owner decided it on 26 December 2026 | [Design](DESIGN.md#windows) |
| **Where two displays meet, both halves are within reach.** Drag a title to the shared edge from either side to give the window that half. Keep dragging to move it across. The owner asked for this on 29 December 2026 | [Design](DESIGN.md#windows) |
| **One bar at the bottom,** the taskbar, with the Start menu, a button for every window, and the tray. No bar at a side. The owner decided it on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| **Quick Launch keeps shortcuts beside Start and one button for every window.** The owner chose this on 28 December 2026 over grouping windows under a pinned icon. Show the desktop stays first. The other shortcuts can be added, moved and removed. | [Design](DESIGN.md#the-taskbar), [Profiles](PROFILES.md#the-taskbar) |
| **Keep after restart works on individual files.** The rule names a path. Explorer updates it on moves and renames, removes it on deletion and restores it on Undo. Changes made by other programs leave the rule at its original path. Only **Include in repository** puts the contents in Git. The owner decided it on 28 December 2026 | [Profiles](PROFILES.md#individual-files) |
| **Explorer leaves folder windows closed after a restart or a new sign-in.** When Explorer starts again during the same session, including after an update, the open folders come back. The owner decided it on 28 December 2026 | [Design](DESIGN.md#explorer) |
| **Create shortcut puts the shortcuts beside the selected files and folders.** Explorer selects the new links so they can be cut and pasted on the desktop. For a read-only folder it offers to create them on the desktop instead. The owner chose 17BI on 28 December 2026 | [Design](DESIGN.md#explorer) |
| **The house beside Up in Explorer takes you to your home folder.** Pointing at it shows “Home”. The owner chose 2A on 28 December 2026 | [Design](DESIGN.md#explorer) |
| **The app for files is Explorer.** It works in one window, with Back, Forward, Up and an address. What Doma adds, such as **Keep after restart**, sits where an office PC of 2000 had something of the same kind. The owner decided it on 26 December 2026 | [Design](DESIGN.md#explorer) |
| **Its whole name is Doma Explorer,** wherever the program itself is named, and Explorer is enough in a sentence. It names several files at once, shows the folders that fit an address, lets people choose the columns, and knows the middle button and the side buttons of a mouse. Its search looks for names only, not into files. These stay out: tabs, two folders side by side, a preview with `Space`, places of one's own, folders on the network, more panes, tags and libraries, a ribbon, and archives that pretend to be folders. Pictures do show as thumbnails. The owner chose on 27 December 2026 | [Design](DESIGN.md#explorer) |
| **These two aren't built:** middle-click paste in Doma's own text fields, and dragging between X11 and Wayland apps, together with dropping text and pictures from other apps onto Explorer. Terminal's own middle-click paste stays, and so does dropping files. The owner decided it on 27 December 2026 | [Roadmap](ROADMAP.md#m10-loose-ends) |
| **My Computer shows the disks and how full they are, and neither Home nor the Trash.** Each disk has a bar under its name. The owner asked for the disks on 27 December 2026 and chose the bar out of three proposals. The others were large icons as in Windows 2000, and one line for each disk in two groups | [Design](DESIGN.md#explorer) |
| **The icon for this computer is My Computer, and the button with the menu is Start,** as in Windows 2000. The product is still called Doma. The owner decided it on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| **Programs in the Start menu has folders.** Doma makes them by what the apps are for, and all of its own but the games are in **System apps**. The owner asked for folders and for that one on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| **The Start menu is that of Windows 2000,** line by line and with its band from black to blue. The owner chose it on 27 December 2026 over one with small icons and one that begins with the programs used most | [Design](DESIGN.md#the-taskbar) |
| **Doma Update is the one window for updates.** The source and **Check now** stay at the top, the changes in the middle and progress and the next action at the bottom. It takes over the Updates tab in System Properties and the windows Doma build and Change Doma. **Install** still does an ordinary update in one click. For a change of source, **Use this source** prepares the reviewed version and **Activate** switches to it. The owner chose the compact Windows 2000 form B on 30 December 2026 | [Design](DESIGN.md#doma-update), [Where Doma comes from](INSTALLER.md#where-doma-comes-from) |
| **When Doma comes from a folder, checking for updates finds local edits.** One click rebuilds and activates them. The owner decided it on 28 December 2026. On 30 December the owner also chose to show the running commit, the latest commit in that folder and how many commits the computer is behind. Edits count separately. When the history is missing or has split, show the changed files without guessing a count | [Design](DESIGN.md#doma-update) |
| **Install from a folder uses the selected build server.** The local server or the paired computer builds Doma programs with lighter optimization, keeping dependencies optimized. Send only the required source, including tracked edits. Check the results and switch systems on this computer. An unavailable or incompatible server stops the update until you retry. With Build server off or set to normal, a new Folder build waits for a server to be selected. Matching installed programs can be reused when the source is unchanged. The owner chose Folder builds on 29 December 2026 and extended the Cargo build on 30 December 2026 | [Rust builds](ARCHITECTURE.md#rust-builds) |
| **Doma Update shows download progress in bytes** with one package name and how many more are on their way. If the total is unknown, the amount received stands on its own. The owner chose this on 28 December 2026 over several names above the bar and a percentage | [Design](DESIGN.md#doma-update) |
| **While Doma compiles, Doma Update counts packages built** and names the first one being built, with how many more are under way. The owner chose this on 28 December 2026 over a percentage with several names and a list of all the builds | [Design](DESIGN.md#doma-update) |
| **What was called Updates is Doma Update,** as Windows has Windows Update. The command and the ID stay `updates`. The owner decided it on 27 December 2026 | [Design](DESIGN.md#doma-update) |
| **Doma Update began with one look and one button.** A large sign, a sentence, what is new, and **Install**, which does everything up to the end. The list folded out below it. The owner chose it on 27 December 2026 over a page like the web site of Windows Update, an assistant with one question at a time, and a list to choose from like Add/Remove Programs. The compact form of 30 December keeps the one click for ordinary updates | [Design](DESIGN.md#doma-update) |
| **The icon of Doma Update is a house between two arrows.** The owner chose it on 27 December 2026 over a globe with Doma's houses and over houses with a green arrow | [Design](DESIGN.md#doma-update) |
| **3MF files show the full icon of the app that opens them.** Without an icon, they show the one for 3D models. The owner chose 23A on 28 December 2026 | [Design](DESIGN.md#explorer) |
| **Open with is in the menu of a file, once or for always.** A choice for always is in the profile, one line for each kind of file, so that it is there again after a new installation. The owner chose both on 27 December 2026 | [Design](DESIGN.md#explorer), [Profiles](PROFILES.md#which-app-opens-a-file) |
| **Explorer extracts archives, and compresses to ZIP.** It has Extract here, Extract to and Compress in the menu. An archive isn't shown as a folder, because that is slow and confusing. No RAR, and no passwords for new archives. The owner agreed to that on 27 December 2026, and what a double-click does is proposed | [Design](DESIGN.md#explorer) |
| **Only temporary items have a small clock on the icon.** Kept and temporary items stand in one list without zones or shading. The owner decided it on 26 December 2026 | [Design](DESIGN.md#explorer) |
| **Explorer shows what is in the repository.** A Git sign stands beside the lower right of every included large icon, with a lock above it when encrypted. Names keep their usual color. The side pane explains both signs. The owner chose 4BI on 28 December 2026 | [Design](DESIGN.md#explorer) |
| Everything is set in the free Tahoma, with the pixel letters that the font brings along. The terminal and code have IBM Plex Mono. Both fonts keep their own licenses, the LGPL and the OFL, which are beside them | [Fonts](../crates/look/assets/fonts/README.md) |
| **The 9 in Tahoma's normal weight is the 6, turned upside down,** because the one of Wine is drawn badly. Besides that, only the rule for the joined letters below is changed in the normal weight. The owner decided it on 27 December 2026 | [Fonts](../crates/look/assets/fonts/README.md#the-9-in-tahomattf) |
| **Tahoma joins "fi" and "fl" only for whoever asks,** in both weights and in every app, as in Doma's own windows. The joined ones of Wine are thin in the bold weight and have no pixel letters there for most sizes. For whoever asks, they are now the bold letters beside each other. Nothing else in the bold weight is changed. The owner reported the thin "fi" on 29 December 2026 | [Fonts](../crates/look/assets/fonts/README.md#the-joined-letters) |
| The unlock screen is night and day: dark houses, a light for each letter, and day breaks when the disk opens. The owner chose it on 26 December 2026 | [Design](DESIGN.md#unlocking-the-disk) |
| The wallpaper is the lake until somebody chooses another one. Plain blue stays in the list. The owner chose it on 26 December 2026 | [Design](DESIGN.md#the-look) |
| **The underscore on the button that minimizes stays left of the middle and low,** as in Windows 2000: 4 pixels before it and 6 behind it. The other signs in a title stand in the middle. The owner decided it on 26 December 2026 | [The rules](../design/README.md#shell) |
| **Control Panel opens in Classic View with five groups of large icons.** The owner chose the headings on 28 December 2026. They replace the separate Category View chosen on 26 December. Each page still has its own window and changes take effect at once, without **OK** or **Apply** | [Design](DESIGN.md#control-panel) |
| Tailscale sends no logs to its makers, and no switch in Doma turns that on. The owner decided it on 26 December 2026 | [Security](SECURITY.md#the-private-network) |
| **Doma has no SSH server for now.** The switch **Sign-in from other computers** is gone. A profile that still has it loads as before, and if it was on, it is off. Whoever wants a server turns one on with Nix code of their own. The owner decided it on 28 December 2026 | [Profiles](PROFILES.md#when-the-format-changes) |
| Tailscale shows its devices as icons, as My Network Places did, and has a sign of its own in the tray. The owner chose both on 26 December 2026 | [Design](DESIGN.md#tailscale) |
| The icon of Tailscale is the sign that people know from Tailscale itself, drawn by ourselves. It names their service and nothing else. It is a registered mark of Tailscale Inc., so nobody uses it for Doma itself. The owner chose it on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| **Firefox looks like Doma,** with menu bar and Doma's icons. Only with what Firefox has for that: no patched build, no add-on, and the person's own style sheets go first. This is only about the look, not about [Doma Keys](SECURITY_OPTIONS.md#f-doma-keys). The owner chose it out of three on 26 December 2026 | [Third-party apps](ARCHITECTURE.md#third-party-apps) |
| **Firefox keeps Doma's look with every theme.** Firefox asks for no theme at its first start. Choosing a theme or getting one from Sync leaves Doma's windows and Firefox's own pages as they were. The owner asked for this on 28 December 2026 after Sync brought a dark theme | [Third-party apps](ARCHITECTURE.md#third-party-apps) |
| **A private window of Firefox looks like Doma, too.** The row with its menus is a purple strip with a mask and "Private browsing", so that nobody takes it for another window. The owner chose it out of four on 27 December 2026 | [Third-party apps](ARCHITECTURE.md#third-party-apps) |
| **Firefox has an icon of Doma's own,** a fox around a globe in the style of its first years, drawn here and not copied. Mozilla's [policy](https://www.mozilla.org/en-US/foundation/trademarks/policy/) doesn't allow logos that are confusingly similar to its own. The owner knew that and chose it on 27 December 2026 over the icon that Firefox brings | [Third-party apps](ARCHITECTURE.md#third-party-apps) |
| The taskbar is as high as in Windows 10: 40 pixels, and 60 at a scale of 150%. The first 30 were too small on a laptop. The owner chose it on 26 December 2026 | [The rules](../design/README.md#shell) |
| The keys for the volume and the brightness show their slider at the bottom of the display, above the taskbar. The owner chose the place on 26 December 2026 | [Design](DESIGN.md#how-it-should-feel) |
| **The clock leads to the date and time.** A right-click on it has **Adjust date and time**, which opens that page of Control Panel. A click still shows the month, with the same line below. The owner asked for the right-click on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| **Mail keeps a separate inbox for each Gmail account.** The newest messages come first on the left, with unread subjects in bold. The message is on the right. Reply, mark as read, move to Spam or Trash. No combined inbox, rules, automatic actions on arrival or sorting controls. The owner chose this on 29 December 2026 | [Design](DESIGN.md#mail) |
| **Search Mail on this computer, even offline.** Give search the full width below the toolbar. Search All Mail in the selected account, including sent and archived messages, or narrow it to Inbox. Index readable text and addresses, leaving out attachments, drafts, spam and trash. Allow ordinary spelling mistakes and use quotes for exact words and phrases. The owner chose this on 29 December 2026 | [Mail](DESIGN.md#mail), [privacy](SECURITY.md#mail) |
| **Mail starts with a Gmail app password.** Check the current inbox on opening, on switching accounts, on Refresh and every five minutes while open. Also listen for immediate changes over IMAP IDLE. The owner chose this on 29 December 2026 | [Mail](ARCHITECTURE.md#mail) |
| **Undo the last move to Spam or Trash.** The message goes back to the inbox in the same Gmail account. The owner chose this on 29 December 2026 | [Mail](DESIGN.md#mail) |
| **Reading leaves a message unread.** Only **Mark as read** or a reply that Gmail has accepted marks it as read in Mail. An unfinished reply goes to Gmail Drafts, with a local copy if the connection breaks. The owner decided this on 29 December 2026 | [Mail](DESIGN.md#mail) |
| **Replies can include other people.** Offer Reply all and editable To and Cc. Keep local and Gmail draft recovery, including the addresses. The owner chose this on 29 December 2026 | [Mail](DESIGN.md#mail) |
| **Format mail offline in a separate process without rights. Never run scripts.** Show formatted text on opening. The drawing process gets no network, personal files or credentials. If isolation or drawing fails, keep showing plain text. The owner chose this on 29 December 2026 | [Mail](SECURITY.md#mail) |
| **Use a classic Windows 2000 message header.** Show the addresses, date and subject above the reading pane. Let the user choose and open an attachment. The owner chose this on 29 December 2026 | [Mail](DESIGN.md#mail) |
| **Show a large sender logo beside both Inbox lines, with initials for people and a full-size envelope otherwise.** Keep unread subjects bold. Automatic lookups of sender domains start off and can be enabled for each receiving account. Only visible Inbox rows can trigger them. The owner chose this on 29 December 2026 | [Mail](DESIGN.md#mail), [privacy](SECURITY.md#mail) |
| **Calculator is the one of Windows 2000 in its standard view,** with blue and red letters, a memory and nothing scientific. **%** is always a part of the first number, as it was then. There is no strip with the last calculations: the owner chose the simple one on 27 December 2026 | [Design](DESIGN.md#calculator) |
| **Paint is the one of Windows 2000,** with the spray can, the paint bucket and the row of colors. The owner asked for it on 27 December 2026, because it completes the set with Notepad and Calculator, and above all to mark something on a picture of the screen and send it: that way comes first and has the fewest steps. So a picture that `Print` has taken opens with a red ellipse ready to draw. The pencil has hard edges as it had then, and everything else smooth ones. There are no layers and no filters | [Design](DESIGN.md#paint) |
| **System Properties takes the place of About Doma,** as a sheet with tabs like the one of Windows 2000. What this computer is and which Doma and profile run on it are one question, and two windows would have answered half of it each. It has everything that About Doma had. In profiles, addresses and programs it is still `about`, so that whatever names it goes on working. The owner chose it out of two on 27 December 2026 | [Design](DESIGN.md#system-properties) |
| **The tab Advanced in System Properties has three groups with a button each,** as in Windows 2000: Your profile with **History…**, Startup and Recovery with **Recovery key…**, and Problems with **Event Viewer…**. The owner chose it from pictures on 28 December 2026 | [Design](DESIGN.md#system-properties) |
| **Device Manager is a tree,** as in Windows 2000, and a double-click opens the properties of a device in a window of its own. The other two designs had the properties beside the tree, or began with a page about what is wrong. A yellow mark and an open group say that, too. It only reads: drivers come with Doma, and nothing is switched there. The owner chose it out of three on 27 December 2026 | [Design](DESIGN.md#device-manager) |
| **Minesweeper comes with Doma,** as it was in Windows 2000: the same rules, sizes and window, with pictures drawn here. It is under **Games**, because people look for a game there and not in **System apps**. The owner asked for it on 27 December 2026 | [Design](DESIGN.md#minesweeper) |
| **Printers is the folder of Windows 2000,** with a window for what waits and the black tick at the default printer. The other two designs had everything in one window, or tasks at the left as in XP. First come printers that need no driver, in the network and on USB. Drivers and more properties are for later, and scanning isn't wanted now. The owner chose it out of three on 27 December 2026 | [Design](DESIGN.md#printers) |
| **Doma finds the driver of an older printer by itself** and installs it with one click, and the list by maker and model is behind **Choose…**. The other two designs began with that list, or with a search. The first drivers are those that are free, small and bring no other language along: brlaser, SpliX and two of Epson. Gutenprint, HP and foo2zjs come later, because they bring Perl, Python or a compiler, and drivers that aren't free stay out. The owner chose it out of three on 27 December 2026 | [Design](DESIGN.md#printers) |
| **Services shows the real services of systemd,** as in Windows 2000, and at first only those that somebody may want or not. Doma asks before it stops one that the system needs, and then does it. The owner chose this on 28 December 2026 over switches in Control Panel and a tab in Task Manager | [Design](DESIGN.md#services) |
| **The print window has the page beside it,** and it is the same one for Notepad, Paint and Picture Viewer. A change shows on the page at once, so there is no Page Setup. The other two designs were the window of Windows 2000 with a printer as an icon, and a small one with only the printer, the pages and the copies. The owner chose it out of three on 27 December 2026 | [Design](DESIGN.md#the-print-window) |
| **Event Viewer shows the journal line by line,** as in Windows 2000, with a log each for apps, Doma, security and the system. The other three designs told a story by days, began with what went wrong, or put both together. They needed sentences of Doma's own about what others have written. The type of a line is what its source says, so Doma's own programs write it in front of each of theirs. The owner chose it out of four on 27 December 2026 | [Design](DESIGN.md#event-viewer) |
| **Doma has a text editor of its own, Notepad,** as simple as the one of Windows 2000: one window for each file, no tabs, no line numbers and no colors for code. The other three were Zed, Mousepad in Doma's colors, and a Notepad with all of that. Zed alone is a download of 167 MB, and its menus and fields can't look like Doma's. The owner chose it out of the four on 27 December 2026 | [Design](DESIGN.md#notepad) |
| **Solitaire comes with Doma, with the bouncing cards after a win,** so that Minesweeper isn't alone. It is the one of Windows 2000 with the same points and options, and all cards are drawn here. Undo goes back to the deal and not a single step. Left out are moving only the outline of a card, and taking the dollars of Vegas along to the next game. The owner asked for it on 27 December 2026 | [Design](DESIGN.md#solitaire) |
| **Doma has a picture viewer of its own,** like the one of Windows XP: the picture and one row of buttons. The owner chose it on 27 December 2026 over a finished viewer in Doma's colors and over one with menus and a status bar. [What it leaves out](DESIGN.md#picture-viewer) is a library, PDF and films | [Design](DESIGN.md#picture-viewer), [Below](#pictures) |
| **Explorer has thumbnails in the thin frame of Windows XP,** and Pictures with the folders in it opens that way until somebody chooses another view there. The pane at the left shows the picture that is selected, as Windows 2000 did. The owner chose all three on 27 December 2026. A preview with `Space` was offered, too, and isn't wanted | [Design](DESIGN.md#explorer) |
| **Task Manager is the one of Windows 2000 with two more tabs,** Startup and Problems. The other three designs had a yellow line instead of the tabs, one list with colors and the chosen process beside it, or a small window first. The owner likes how Olo's Activity Monitor notices a stuck program, and wanted that in a window that feels like the old one. The owner chose it out of four on 27 December 2026 | [Design](DESIGN.md#task-manager) |
| **In Task Manager, 100.00% in Processes means one logical processor.** The CPU column shows two decimal places and a percent sign, even above 100%. The total at the bottom counts all processors together, up to 100%. The owner chose this on 28 December 2026 | [Design](DESIGN.md#task-manager) |
| **Task Manager ends anything** after one sentence about what will happen, Doma's own parts and those of the system included. For what belongs to root it uses `sudo`, which asks for no password in Doma. It never ends anything by itself. The owner decided it on 27 December 2026 | [Design](DESIGN.md#task-manager) |
| **Whether an app answers is only asked after a click or a key,** and once at a time. Asking all the time would wake up every app, also at rest. So a window that nobody uses may be stuck without saying so. The five seconds are those of Windows | [Design](DESIGN.md#an-app-that-doesnt-answer) |
| **What is stuck gets a lower priority by itself, and a balloon says so.** The owner wants to be told and to have a way back, and nothing is ever ended without a question. The kernel tells when an app was busy for a minute, so nobody looks again and again. An app counts as stuck only if several signs agree, because a false alarm is worse than a miss. The owner decided it on 27 December 2026 | [Design](DESIGN.md#when-something-is-stuck) |
| **The desktop goes before apps and before what is started in Terminal,** with ten times the weight. For that, each tab of Terminal has a group of its own. `tmux` and `nohup` go on after signing out, as before. Doma's own apps stay with the desktop. The owner chose it on 27 December 2026 | [Architecture](ARCHITECTURE.md#who-goes-first) |
| **What you see goes before what is hidden, and the app in front before all others.** There is no setting for it. The owner chose it on 27 December 2026, and the weights are measured | [Architecture](ARCHITECTURE.md#who-goes-first) |
| **300 MB of memory stay with the desktop,** less on a computer with up to 4 GB, and the sound is never compressed. The owner chose it on 27 December 2026 | [Architecture](ARCHITECTURE.md#who-goes-first) |
| **When memory runs out, an app ends and never the desktop,** and a build before an app. The owner chose it on 27 December 2026 | [Architecture](ARCHITECTURE.md#who-goes-first) |
| **The compositor's thread for input and pictures has a real-time priority,** and no other part of Doma. It loses it if it runs in circles. The owner chose it on 27 December 2026 | [Architecture](ARCHITECTURE.md#who-goes-first) |
| `Ctrl+Alt+Del` opens a small box as in Windows 2000, without **Change password**. The owner chose it on 27 December 2026. **Sign out…** asks first, which is proposed | [Design](DESIGN.md#ctrlaltdel) |
| **Doma has a terminal of its own,** and no other one comes with it. Its emulation is [`alacritty_terminal`](https://github.com/alacritty/alacritty/tree/master/alacritty_terminal), which thousands of programs are tried with, and everything around it is Doma's: the window, the letters, the keys. Left out on purpose are panes, pictures, ligatures, themes and a color editor, profiles, sessions that survive a restart, plugins, a start page, transparency, groups of tabs and a status bar. The owner decided it on 27 December 2026 | [Design](DESIGN.md#terminal) |
| Terminal says that it is `xterm-256color`. Every computer that somebody signs in to with SSH knows that name, and `vim` or `htop` there work at once. A name of its own would have to be installed on each of them first. What goes beyond it, programs find out by asking | [Design](DESIGN.md#terminal) |
| Every key with a picture does what it shows, as on a ThinkPad T460s and other popular keyboards. The kernel alone turns the radios, so that nothing happens twice. The owner asked for the keys on 26 December 2026, and what each one does is proposed | [Design](DESIGN.md#keys-with-a-picture) |
| The power button asks what the computer should do, with the question of the Start menu. Where nobody can ask, it turns the computer off. The owner asked for the question on 27 December 2026 | [Design](DESIGN.md#the-power-button) |
| **One line below Starting Doma says what goes on,** and what everything waits for if something takes long. The owner asked for more details there, and chose the line on 27 December 2026 over a list that ticks off and a bar | [Design](DESIGN.md#unlocking-the-disk) |
| Doma has its own compositor, session manager, greeter, lock screen, taskbar, notifications and core apps, in Rust | [Architecture](ARCHITECTURE.md#the-pieces) |
| The desktop is written on Smithay, with a toolkit of its own. That gives full control over the design, and makes the road to the first window longer | [Architecture](ARCHITECTURE.md#the-toolkit) |
| The toolkit stands on existing Rust libraries, if the trial in M0 confirms them | [Below](#what-the-toolkit-is-built-from) |
| Tapping `Super` opens the Start menu, and the first letter you type there opens Search | [Design](DESIGN.md#search) |
| Every window gets Doma's frame and title bar, those of third-party apps too | [Design](DESIGN.md#windows) |
| Third-party apps run through Wayland and XWayland, with [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite) for X11 apps | [Architecture](ARCHITECTURE.md#third-party-apps) |
| **Copy to clipboard** beside the instructions in Recovery Key copies the 24 words in order, separated by spaces. The owner chose this layout from pictures on 28 December 2026 | [Security](SECURITY.md#secrets) |
| `Alt+Shift+3` takes a picture of the screen like `Print`, and `Alt+Shift+4` selects an area like `Shift+Print`. During selection, `Ctrl+C` copies the area without pressing Enter first | [Snipping Tool](DESIGN.md#snipping-tool) |
| **Users and Passwords shows when the recovery key is set up** and a short public key ID. **Replace Recovery Key…** repeats that ID and warns about earlier versions before making new words. **Cancel** is the default. The owner chose this layout from pictures on 28 December 2026 | [Security](SECURITY.md#secrets) |
| **A clipboard helper can copy only for the app with the keyboard.** Doma checks that both connections belong to the same process. The helper can check and clear only the very copy it still supplies. The owner chose this for 1Password on 28 December 2026 | [Architecture](ARCHITECTURE.md#third-party-apps) |
| The desktop is replaced in place while windows stay open | [Architecture](ARCHITECTURE.md#replacing-the-desktop-in-place) |
| When nobody is there, a picture comes, the session locks, the displays switch off and the computer sleeps, each after a time of its own, and different on battery. Not while a video plays. The owner asked for a lock that works by itself on 27 December 2026 and saw the times the same day: the picture after 5 minutes and the password after 10, the displays off after 15 plugged in and after 10 on battery, sleep never plugged in and after 20 on battery. Before that, displays off after 10 minutes and the lock after 15 were settled, but then a picture would hardly ever be seen | [Profiles](PROFILES.md#when-nobody-is-there), [Architecture](ARCHITECTURE.md#when-nobody-is-there), [Design](DESIGN.md#when-nobody-is-there) |
| **The lock screen shows a street at night at first,** with lights in the windows. The owner chose it on 27 December 2026. The village and the lighthouse are in the list as well, and the flying houses aren't | [Design](DESIGN.md#when-nobody-is-there) |
| **Main is a check box in Display Properties.** The owner chose it and the full taskbar on every extended display on 28 December 2026. One display asks for the password and its scale is used from the first picture when possible. | [Design](DESIGN.md#several-displays), [Profiles](PROFILES.md#several-displays) |
| **Display Properties is one window again,** as in Windows 2000, with a line of time on the tab Screen saver. The owner chose it on 27 December 2026 over the same window with sentences and over a page of its own with four monitors: the order is visible without reading | [Design](DESIGN.md#when-nobody-is-there) |
| **Whoever turns the password off isn't asked for it after sleep either.** The owner decided it on 27 December 2026. Before that, every sleep locked. Turning it off stays a sensitive setting, and asking for the lock still locks | [Profiles](PROFILES.md#when-nobody-is-there), [Security](SECURITY.md#sensitive-settings) |
| **Mouse Properties is the one of Windows 2000** with the tabs Buttons, Pointers, Motion and Hardware, one for the touchpad, and one for the TrackPoint while there is one. The owner chose it on 27 December 2026 over one page and over a tab for each device, of which the tab TrackPoint comes. Pointers come in three sizes and in no other shapes, and `Ctrl` twice shows where the pointer is if the owner turns that on | [Design](DESIGN.md#mouse-properties) |
| **Power Options is the one of Windows 2000** with four tabs, and Alarms, Power Meter and Advanced are as there. The owner chose it on 27 December 2026 over one page, over three choices and over two tabs | [Design](DESIGN.md#power-options), [Profiles](PROFILES.md#power) |
| **A UPS has its own tab in Power Options**, as in Windows 2000. The owner chose it on 28 December 2026 over a line on Power Mode. A desktop with a UPS keeps the same power mode and times through a power cut. Its warnings say which device is running low | [Design](DESIGN.md#power-options), [Architecture](ARCHITECTURE.md#the-lid-the-battery-and-the-speed) |
| **Three power modes instead of schemes:** Power saver, Balanced and Performance, as in today's Windows, each for plugged in and on battery. The owner decided it on 27 December 2026, because a list of schemes is a strange way to set times | [Design](DESIGN.md#power-options), [Profiles](PROFILES.md#power) |
| **Notification Center is always behind the bell.** On 28 December 2026 the owner chose the compact panel and a red count over the lower right of the yellow bell. A silver bell without a number means everything is read or dismissed. Selecting a message marks it read and shows its buttons inside a navy border. The × on each message dismisses it directly. Reading and opening keep the message | [Design](DESIGN.md#the-taskbar) |
| **Stay awake is a cup of coffee in the tray, always and on every computer the same.** A click on it opens a menu, with either button: until somebody turns it off, 15 minutes, 1 hour, 4 hours or 1 day, then **Even with the lid closed** and **Allow sleep**. The owner chose all of that on 27 December 2026. Before that, the cup was only there while it was on, a click ended it, and a computer without a battery had a plug. The panel of the battery has one line that turns it on and off, because a panel opens no menu to the side | [Design](DESIGN.md#stay-awake) |
| **A closed lid locks the session while the computer stays awake,** and everything goes on running. The owner decided it on 27 December 2026, because nobody looks after a closed laptop. *Do nothing* for the lid in Power Options stays without a lock | [Design](DESIGN.md#stay-awake) |
| **Doma asks before a program from outside lets the closed lid do nothing,** as it does for the password. The owner decided it on 27 December 2026. Every other choice for the lid, the way back and Power Options need no question | [Security](SECURITY.md#sensitive-settings), [Profiles](PROFILES.md#power) |
| **The taskbar and the icons are on the first display and come back with it,** as on Windows. The panel of a laptop is the first one, whatever was plugged in and out since. Before that, they stayed where they had fled to | [Architecture](ARCHITECTURE.md#displays-that-come-and-go) |
| **`Super+P` opens a list with the four ways to use several displays, as on Windows:** only the first, duplicate, extend, only the second. Display Properties has the same four in a drop-down list, and each set of displays that is plugged in together remembers its own. The owner chose it on 27 December 2026 over a row of pictures as in Alt+Tab and over a dialog, and that no word assumes a laptop | [Design](DESIGN.md#several-displays) |
| **`Super+Shift` with an arrow moves a window to the display on that side,** as in Windows. The owner asked for such keys on 27 December 2026 ([Proposed](#filled-in-by-these-docs): the words **Move to the other display** in the window menu, and that the size changes in proportion) | [Design](DESIGN.md#windows-on-several-displays) |
| **Windows can have half of the screen, as in Windows since version 7,** with `Super+Left` and `Super+Right` or by dragging the title to an edge. The line that shows where the window goes is the plain one of Windows 2000, without glass or movement. The owner asked for it on 28 December 2026 ([Proposed](#filled-in-by-these-docs): in a corner the side counts, a window can be halved only if it can be maximized and isn't a question, and a new window opens on the half where that app was last) | [Design](DESIGN.md#windows) |
| **Sounds and Multimedia is the one of Windows 2000** with Sounds, Audio and Hardware, and a Volume Control with a column for each app. The owner chose it on 27 December 2026 over one page and over the columns alone. The menu in the tray shows no level, so that the microphone is only on while a window shows it | [Design](DESIGN.md#sounds-and-multimedia) |
| **Doma sounds like bells, and its Trash like paper.** The owner chose both by ear on 27 December 2026: the bells over an electric piano and small bells of glass, and one of three ways to crumple a sheet. Microsoft's sounds aren't in Doma, because they aren't ours. Doma's are worked out from numbers, so nobody else has any right to them. There are no sound schemes | [Design](DESIGN.md#sounds) |
| **The installer always asks for a time zone.** Search by city, country, abbreviation or UTC offset, with a preview of the local date and time. A fresh installation has no selection. A restored setup offers its saved zone. The owner chose this over a calendar and a drop-down on 28 December 2026 | [Installer](INSTALLER.md#the-time-zone) |
| **The keyboard has two windows, as in Windows 2000:** Keyboard Properties and Regional Options, with a picture of the keys in **Add…**. `Super+Space` goes to the next layout, and two letters in the tray, white on navy blue, say which one is in use. The installer asks for the keyboard on a page of its own, before the first password. The owner chose all of it on 27 December 2026. That each window remembers its own layout was left out for now | [Design](DESIGN.md#the-keyboard), [Installer](INSTALLER.md#the-keyboard), [Profiles](PROFILES.md#the-keyboard-the-language-and-the-formats) |
| **No hibernation for now.** It needs room on the disk as large as the memory, and after an update the new version can't bring back what the old one has saved. The owner decided it on 27 December 2026 | [Design](DESIGN.md#power-options) |
| **A folder that waits for programs keeps its bar and lists each process with its PID.** The bar stands at 99%, and under it each process has a row, such as "cargo (38219)". There is no message box. The owner chose it on 28 December 2026 | [Design](DESIGN.md#explorer) |

### Pictures

| Decision | More |
| --- | --- |
| **Photos of phones (HEIC) are shown,** by a part of their own that can be left out at any time. Its codec has patents, and the authors of the library leave it to whoever uses it to find out about licenses. The owner knew that and decided it on 27 December 2026. Without that part, Doma says that it can't show this kind of picture yet | `doma.heic`, [Architecture](ARCHITECTURE.md#pictures) |
| Pictures are read by a process without rights, one for each. (Proposed) | [Security](SECURITY.md#pictures-from-strangers) |
| Thumbnails are only in memory, and not in `~/.cache/thumbnails` where other desktops keep them. A small copy of a photo that was deleted, encrypted or is on a USB drive would stay behind there. What is on the screen is made again within a moment. (Proposed) | [Architecture](ARCHITECTURE.md#pictures) |
| A photo that is saved turned keeps all of its pixels as they are. Only JPEG has a place for that which every program knows, so others can be turned for looking only. (Proposed) | [Design](DESIGN.md#picture-viewer) |

### The system

| Decision | More |
| --- | --- |
| **One Doma computer can build Rust projects for another.** Give the laptop the PC's IP address, including its Tailscale address. Ordinary Cargo commands from a person or a coding agent send the current files, including uncommitted edits. Worktrees can build at once, reuse finished dependencies and get their own results back. The owner chose this on 29 December 2026 | [Development](DEVELOPMENT.md#building-rust-on-another-computer) |
| **The build server shares compatible dependencies across projects.** Different lockfiles can have libraries in common. Reuse depends on each library's version, features, toolchain and other compiler inputs. Each worktree keeps its own target folder. The owner chose this on 30 December 2026 | [Rust builds](ARCHITECTURE.md#rust-builds) |
| **LLVM and mold are the build server defaults.** Choose the backend and linker independently. A project may use Cranelift or Wild, and individual packages may use another backend. Doma opts into Cranelift for development in its root `Cargo.toml` and leaves `vello_cpu`, `vello_common`, what encrypts and what reads pictures on LLVM. A person or an agent can override the choice for one command. The owner chose this on 29 December 2026 | [Build tools](DEVELOPMENT.md#choosing-build-tools) |
| **Build tools shows explicit values in bold and inherited ones in regular type.** Name the source file next to its value. Keep dependencies separate from workspace packages and show them in the tree only when they have an override. The owner chose this on 29 December 2026 | [Build tools](DEVELOPMENT.md#choosing-build-tools) |
| **Show the files, exact bytes and elapsed seconds for uploads and downloads separately** in each build report. Show the tools used and where the settings came from. The owner decided this on 29 December 2026 | [Build Monitor](DESIGN.md#build-monitor) |
| **Keep running and waiting jobs above a separate History list.** Show each task with an icon and a verb, progress when the total is known, and current CPU and RAM beside each running job. Sum these readings for each build computer in the heading. The owner chose this layout on 29 December 2026 | [Build Monitor](DESIGN.md#build-monitor) |
| **The steel hammer is in the tray while Build server is on.** It counts running and queued jobs together in the same red badge as the bell. It opens a list like Notification Center with a progress bar for each known total and **Open Build Monitor**. The owner chose this on 29 December 2026 | [The taskbar](DESIGN.md#the-taskbar) |
| **Tests run on the build server by default.** Both computers show running and past jobs, with a detailed report for each build and test run. If the PC can't be reached, fail within a few seconds. A local build takes an explicit choice. The owner decided this on 29 December 2026 | [Build Monitor](DESIGN.md#build-monitor) |
| **Measure individual tests automatically.** For compatible `cargo test` requests the build server runs nextest, then Cargo for enabled documentation tests. Keep one report for both phases. Never retry a test automatically. The owner chose this on 29 December 2026 | [Development](DEVELOPMENT.md#building-rust-on-another-computer) |
| **Every new remote pairing needs a one-time code**, even on Tailscale. A build on this computer uses a private local connection. The owner chose this on 29 December 2026 | [Security](SECURITY.md#the-build-server) |
| **Build server starts off**, on new installations and upgrades. Enabling it for the first time selects the local build server. Accepting incoming builds is a separate choice. Normal Cargo, monitored local builds and a single paired remote server are mutually exclusive destinations. The owner chose this on 29 December 2026 | [Development](DEVELOPMENT.md#building-rust-on-another-computer) |
| **Builds start isolated.** The owner can allow the network and specific devices for a project on the computer that builds it. That computer also controls simultaneous builds, processor and memory use, history and compiler cache limits. The owner chose this on 29 December 2026 | [Security](SECURITY.md#the-build-server) |
| Doma is built on the current stable NixOS release, 26.11 today, with inputs pinned in `flake.lock` | [Architecture](ARCHITECTURE.md#what-nixos-does) |
| **The original plan for 0.3.0 paired M11 and M13.** The app layer shipped earlier, in 0.2.4. App isolation was built for 0.3.0 on 29 December 2026 | [Roadmap](ROADMAP.md#m13-apps-that-ask) |
| **Changes leave the build step by step:** first apps, then services, then the settings that are built into the system. NixOS stays meanwhile, and only after that Doma decides whether it still needs it. The owner agreed on 27 December 2026 | [Fast changes](FAST_CHANGES.md) |
| **Packages come from nixpkgs, also if Doma leaves NixOS one day.** Doma never builds and patches all of them itself. The owner said so on 27 December 2026 | [Fast changes](FAST_CHANGES.md#4-does-doma-still-need-nixos) |
| Doma gets an app layer of its own and doesn't use Nami or NamiOS. The owner agreed on 27 December 2026 | [Fast changes](FAST_CHANGES.md#what-else-was-considered) |
| **With the app layer, an installed app is there at once,** without **Activate**. The owner decided it on 27 December 2026 | [Architecture](ARCHITECTURE.md#the-app-layer) |
| **Each commit is an entry in the boot menu, with its system, its apps and its settings.** Installing an app, removing one and changing a setting, such as the wallpaper, are changes, and one commit can hold many of them. Starting an entry leads to the same place as going to that version in History. The owner decided it on 27 December 2026 | [Architecture](ARCHITECTURE.md#from-the-menu-before-the-start) |
| **Apps come from nixpkgs, then from Flathub, then from downloaded files.** Not from the AUR and not from Homebrew. The owner agreed on 27 December 2026 | [App isolation](APP_ISOLATION.md#where-apps-come-from) |
| **Every app that you install from now on is isolated,** whether it comes from nixpkgs, from Flathub or from a file. On 27 December 2026 the owner had agreed to leave those from nixpkgs for later, and on 29 December 2026 chose to have them right away | [App isolation](APP_ISOLATION.md#which-apps-are-isolated) |
| **Software says what an app with a part in the system costs:** *It becomes a part of the system. That takes some minutes, and you activate it at the end.* In the menu before the start, the line for changes without a commit is called *Not committed yet*. The owner chose both on 27 December 2026 | [Design](DESIGN.md#software) |
| **A new app may do nothing, but it can ask,** for each address, file, folder and program by itself. Every answer can be changed later, in the properties of the app and for all apps together in Control Panel. The owner decided it on 28 December 2026 | [App isolation](APP_ISOLATION.md#what-the-owner-decided) |
| **A history of what apps did to files is planned,** and not for the nearest releases. The owner asked for it on 28 December 2026 | [What apps did to your files](FILE_HISTORY.md) |
| **What came together with an app may start from the beginning,** such as `ffmpeg` in Kdenlive. Every other program is a question. The windows for all of this are chosen. The owner decided it on 28 December 2026 | [App isolation](APP_ISOLATION.md#the-windows) |
| **Apps that were there before isolation go on without a room,** with **Allow everything**, until you say otherwise. In a room they would find an empty home folder, without bookmarks and sign-ins. The owner decided it on 29 December 2026 | [Apps from before](APP_ISOLATION.md#apps-from-before) |
| **What each app may do belongs into your profile,** and so into your private repository: a new computer knows it, and History shows each change. The owner decided it on 29 December 2026, against the recommendation to keep the answers on one computer. Built on the same day | [Profiles](PROFILES.md#what-each-app-may-do) |
| **The question about an address asks how far a yes goes,** with the smallest one chosen already, and has one button for yes and one for no. A device at home gets the same window. The owner chose it on 29 December 2026 | [App isolation](APP_ISOLATION.md#windows-without-an-approved-picture) |
| **Everything behind a question about an app goes dark,** and takes no clicks until you have answered. So you see that Doma asks and not an app. The owner chose it on 29 December 2026 | [Design](DESIGN.md#a-question-about-an-app) |
| **Allow is the default button for the camera and the microphone.** All buttons wait a moment before they take a key, and as long as you type. The owner chose it on 29 December 2026 | [App isolation](APP_ISOLATION.md#windows-without-an-approved-picture) |
| **In a question that has just come, the rows are grey as long as the buttons are.** Before, a click in a row was ignored without a sign. The owner chose it on 29 December 2026 over rows that take clicks at once | [Design](DESIGN.md#a-question-about-an-app) |
| **Every app has Properties, also Doma's own.** The tab General is that of a program file in Windows, with the whole path and **Open in Explorer** below it. The tab **Permissions** has all eight answers, and **Addresses...**, **Folders...** and **Programs...** open the lists in windows of their own. Apps that can't be isolated have that tab, too, with a grey Yes everywhere. **Open in Explorer** is also in the right-click menu of an app. The owner chose it from pictures on 29 December 2026, over the tab Shortcut of Windows 2000, over four tabs, and over a list below the answers | [App isolation](APP_ISOLATION.md#the-properties-of-an-app) |
| **Doma's own apps get fixed limits, and no questions.** Each gives up at its start what it never needs, as the [picture reader](SECURITY.md#pictures-from-strangers) does already, and the tab **Permissions** shows what is left. Explorer, Terminal, Task Manager and Control Panel keep everything, because that is their work, and so do the parts that ask and enforce. The owner decided it on 29 December 2026. Archives, Paint, Notepad, Picture Viewer, Calculator, Minesweeper and Solitaire have them. Mail comes next | [Security](SECURITY.md#domas-own-apps) |
| **[Doma Keys](SECURITY_OPTIONS.md#f-doma-keys) replaces oo7.** It keeps the passwords of apps, too, and answers their Secret Service. It takes over what oo7 had, Mail's sign-in at Google among it. Only oo7's unit stays in the system, and nothing starts it, so that the update stops nobody's session. The owner decided it on 30 December 2026 | [Security options](SECURITY_OPTIONS.md#f-doma-keys) |
| **Doma Keys stays the same as 1Password all the time,** because the owner goes on using 1Password on their phone: *it should constantly sync with 1Password (in both ways if possible, but if not - at least import everything from 1Password) … so i can login on new websites here too even if i created new password on my phone*. The owner decided it on 30 December 2026. On the same day they decided how: **through the app of 1Password on this computer,** where Doma keeps no password and 1Password asks once after each unlock. Doma's own sign-in with `op` and a kept password is the second way, although the terms of 1Password forbid keeping it, and a service account the third. ([Proposed](#filled-in-by-these-docs): off until somebody turns it on, and changes of old logins go through the app only once the owner has tried that a passkey survives them) | [Doma Keys](DOMA_KEYS.md#the-same-as-1password) |
| **Twelve pieces of security get built,** in two nights: [Protected files](SECURITY_OPTIONS.md#a-protected-files), [A window for `sudo`](SECURITY_OPTIONS.md#b-a-window-for-sudo), [No crate younger than 7 days](SECURITY_OPTIONS.md#c-no-crate-younger-than-7-days), [A daily look for known holes](SECURITY_OPTIONS.md#e-a-daily-look-for-known-holes), [Nothing starts by itself](SECURITY_OPTIONS.md#g-nothing-starts-by-itself), [A project that starts things](SECURITY_OPTIONS.md#h-a-project-that-starts-things), [A question before a risky paste](SECURITY_OPTIONS.md#k-a-question-before-a-risky-paste), [A key in a commit](SECURITY_OPTIONS.md#l-a-key-in-a-commit) and [A tab that shows root](SECURITY_OPTIONS.md#o-a-tab-that-shows-root) in the first, and [Doma Keys](SECURITY_OPTIONS.md#f-doma-keys), [Was I hit?](SECURITY_OPTIONS.md#j-was-i-hit) and [Keys that lie around](SECURITY_OPTIONS.md#q-keys-that-lie-around) in the second. The owner chose them on 30 December 2026 | [Security options](SECURITY_OPTIONS.md) |
| **Doma's security is for its owner:** one person, a developer, who works in a terminal with coding agents and many dependencies. So protection from scams, helpers from outside, children and guardians isn't wanted. The largest worry is a trusted package that gets a bad version. The owner decided it on 29 December 2026 | [Security](SECURITY.md) |
| **Questions may be exact and may come often.** The owner reads each domain, file and folder in them, and wants to decide about each app and command in detail. So a question says who asks and exactly what for. The owner decided it on 29 December 2026 | [App isolation](APP_ISOLATION.md) |
| **No work on accessibility,** such as a screen reader. Controls keep their names and roles, because tests and agents need them. The owner decided it on 29 December 2026 | [Status](STATUS.md) |
| **Mail asks before downloading external pictures.** Gmail works without a question. **Get pictures…** lists the picture hosts before connecting. Start with **Only this message**. Save an explicit exception for one exact sender in one receiving account separately from older choices about formatting. The separate choice for sender logos never allows a message picture. The owner chose this on 29 December 2026 | [Security](SECURITY.md#mail) |
| **Mail keeps pictures you have loaded for that message on this computer.** Reopening it can reuse the saved pictures offline. The copy gives no permission for another download. The owner asked for this on 29 December 2026 | [Mail](DESIGN.md#mail), [privacy](SECURITY.md#mail) |
| **Something suspicious can be opened in a small VM,** which starts in less than a second and is gone afterwards. crosvm runs it. The owner decided it on 28 December 2026 | [App isolation](APP_ISOLATION.md#in-a-vm) |
| **Software has only Install and Remove,** and no Try. Trying is what people do with an installed app. The owner decided it on 28 December 2026 | [Design](DESIGN.md#software) |
| **Doma's programs keep the libraries they were made with,** also when the owner's packages are newer. So nobody has to compile Doma after an update. The owner decided it on 26 December 2026 | [Architecture](ARCHITECTURE.md#finished-programs) |
| **The source has the hashes of Doma's finished programs.** Computers refuse any other program, and notice before they compile when somebody forgot to upload them. The owner wished for it on 26 December 2026 | [Architecture](ARCHITECTURE.md#finished-programs), [Security](SECURITY.md#finished-programs) |
| **A check for updates downloads nothing.** It says what is new, and everything large waits for a click on **Install**: downloading, building and trying it out. The internet can come from a phone. The owner decided it on 26 December 2026 | [Design](DESIGN.md#doma-update), [Architecture](ARCHITECTURE.md#what-a-check-for-updates-asks) |
| **An update can be stopped** until it is in the profile, and then everything is as before. The owner wished for it on 26 December 2026 | [Design](DESIGN.md#doma-update) |
| Where every byte costs, nothing happens without a click | [Architecture](ARCHITECTURE.md#what-a-check-for-updates-asks) |
| A profile is TOML and holds no code. One Rust service checks and edits it for the GUI and the command line, and Doma generates the Nix code that reads it | [Below](#no-code-in-a-profile) |
| Everything you set up is in the profile. Only what is a part of the system goes through a build. Small settings, such as the wallpaper, shortcuts and kept folders, are read straight from the file | [Below](#small-settings-skip-the-build) |
| **Every setting in every Doma app belongs only in the profile repository.** Loading a profile must bring back the same choices, including those the 16 other apps used to save with their windows or in files of their own. This also covers file dialogs, automatic priority lowering, which senders Mail downloads pictures from in each account and which build tools a project or package uses. Keep app data and work in progress separate from settings. Secrets in the repository must be encrypted. The owner decided this on 29 December 2026 | [App settings](PROFILES.md#settings-in-domas-apps), [Security](SECURITY.md#secrets) |
| **One private repository can hold independent setups on a single branch.** The owner chose this on 28 December 2026, replacing one repository per computer. Everything for one computer lives under `hosts/<hostname>/`, including its lock file and key registry. No shared defaults. The installer has separate choices for a new computer and a replacement, with a new computer selected first. Existing repositories are moved manually, with no automatic migration or one-time conversion code in Doma | [Profiles](PROFILES.md#one-setup-for-one-computer) |
| Changes from the repository arrive when the owner chooses **Get changes**. If the same setting was changed here and there, Doma asks | [Architecture](ARCHITECTURE.md#getting-changes-from-your-repository) |
| **Doma commits finished changes after 30 seconds of quiet or when their window closes.** It pushes after a commit and tries once more at sign-out. Automatic pushes start at least two minutes apart, except at sign-out. A manual push can start at any time. The owner chose two independent checkboxes, both on to begin with, and kept **Your changes** | [Design](DESIGN.md#your-changes), [Profiles](PROFILES.md#automatic-changes) |
| Wi-Fi and Bluetooth stay on or off as they were turned last, whether in Doma, with a key or by another program. The computer remembers that and not the profile, because it belongs to this place and moment. The owner asked for it on 26 December 2026 | [Design](DESIGN.md#control-panel) |
| The root filesystem is reset at every boot. Only chosen folders survive. The previous roots stay for 7 days, and Control Panel can change that | [Below](#how-the-root-is-reset) |
| A new profile lists the personal folders and app data it keeps. Doma keeps both in older profiles too, even without an entry, unless you mark them as temporary | [Profiles](PROFILES.md#what-a-new-profile-keeps) |
| With History, you go back and forth between versions while the desktop is running. Going back never deletes anything | [Design](DESIGN.md#history) |
| Earlier versions stay on the disk for 7 days, and Control Panel can change that | [Design](DESIGN.md#control-panel) |
| Going to an earlier version never asks for a password | [Security](SECURITY.md#no-passwords-after-sign-in) |
| When a new version fails to boot several times, Doma goes back by itself | [Architecture](ARCHITECTURE.md#when-something-fails) |
| **A quiet picture shows for one second when the computer is turned on, and `Space` opens a menu with the versions.** The owner chose it on 27 December 2026 out of three proposals. The others were a window at every start, and one that fills the screen | [Design](DESIGN.md#before-the-start) |
| Doma's menu stands before systemd-boot and decides nothing. systemd-boot still starts every version, counts its tries and is the way out | [Architecture](ARCHITECTURE.md#how-a-computer-starts) |
| **The menu shows the names of the versions,** although the partition with them isn't encrypted. Nothing else that is private may be there. The owner decided it on 27 December 2026 | [Security](SECURITY.md#what-anybody-can-read) |
| **Users and Passwords is one window, with a dialog of its own for the password.** The owner chose it on 27 December 2026 out of three proposals. The others were pages with links, as in XP, and one window with three tabs. The box of `Ctrl+Alt+Del` stays without a way to it | [Design](DESIGN.md#users-and-passwords) |
| **The picture beside your name can be a photo, and Doma takes the middle of it.** The owner chose it on 27 December 2026 out of two proposals. The other one had a second window, where a square is moved over the photo. The photo is a file in the profile and no setting, so that an older Doma still opens the profile | [Design](DESIGN.md#users-and-passwords), [Profiles](PROFILES.md#a-photo-of-your-own) |
| Software offers every package in nixpkgs, by its name there, with well-known apps first | [Design](DESIGN.md#software) |

### The repository and trust

| Decision | More |
| --- | --- |
| Any Doma build may run on any computer, a fork included. People are responsible for whom they trust, so there is no separate trust step | [Security](SECURITY.md#rules) |
| Two switches decide about a file: `include` puts it into the repository, and `encrypted` makes it readable for the owner only. Nothing is included until the owner says so | [Profiles](PROFILES.md#files-in-your-repository) |
| Doma doesn't sync files in the background, for now | [Vision](VISION.md#what-doma-leaves-out) |
| Doma warns about files over 10 MB on their way to a Git host, and blocks nothing. Every host has its own limits | [Profiles](PROFILES.md#files-in-your-repository) |
| Everything comes back from the repository: apps, settings, the included files, and secrets with the recovery key | [Installer](INSTALLER.md#getting-everything-back) |
| There is one repository, and it has to be private, because everything is in it. Doma says so, and warns if strangers can read it | [Below](#one-private-repository) |
| Doma comes from one of five sources: official releases, the official main branch, the releases of a fork, a fork's main branch, or a folder | [Installer](INSTALLER.md#where-doma-comes-from) |
| One resolver makes the snapshot that is tested, activated and installed | [Architecture](ARCHITECTURE.md#one-resolver-one-snapshot) |
| Secrets are encrypted with age and agenix. After a new installation, only the recovery key opens them, and its owner stores it away from the computer | [Security](SECURITY.md#secrets) |
| **Profile folder** beside **Show diff** in **Your changes** opens the current profile repository in Explorer | [Design](DESIGN.md#your-changes) |
| **History** and **Your changes** each have a toolbar button that opens the other window or brings it to the front. The selected version, ticks and draft message stay in place | [Design](DESIGN.md#history) |
| **The author belongs to this copy of the profile repository.** If either name or email is missing, **Commit** asks for both in one dialog, including on existing computers. **Control Panel > Git** has the same dialog under **Change…**. The owner chose this on 28 December 2026 | [Design](DESIGN.md#your-changes) |
| Doma signs in to your Git host with an SSH key that it makes for the computer. Control Panel can change the key | [Design](DESIGN.md#control-panel) |
| Agents have no access to the live desktop by default. You can show one a single window. Letting them control the desktop is deferred | [Security](SECURITY.md#showing-an-agent-one-live-window) |

### Computers and installation

| Decision | More |
| --- | --- |
| **Versions 0.2.4 and 0.2.5 come before app isolation.** The app layer is in 0.2.4. App isolation is for 0.3.0 | [App isolation](APP_ISOLATION.md) |
| The owner's desktop PC comes first, then a Lenovo ThinkPad T460s | [Below](#the-first-computers) |
| The brightness of a built-in screen shares one sign in the tray with the night light. The owner chose the same colored sun or moon on every computer on 28 December 2026. The moon means the night light is on. Only a screen with a backlight that Doma controls gets a brightness slider | [Design](DESIGN.md#the-taskbar) |
| The signs in the tray show how much there is: Wi-Fi is a dot with up to three waves, the speaker has up to three waves, and the sun has more rays the brighter the screen is. The owner asked for that on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| The icon of Wi-Fi is the dot with three waves everywhere, as in the tray, and no router. The owner chose it on 26 December 2026 | [Design](DESIGN.md#the-taskbar) |
| Wi-Fi networks are sorted by strength, the one in use always first, and the list doesn't move under the pointer. A small lock and the signal stand in every line, in the menu of the tray as in Control Panel. The password of every network that is remembered can be included, also out of range. The owner asked for all of that on 26 December 2026 | [Design](DESIGN.md#networks) |
| The Wi-Fi page has **Refresh** opposite **Hidden network…**. It says when it looks for networks and waits at least three seconds between clicks. The owner chose this on 28 December 2026 | [Design](DESIGN.md#networks) |
| Wi-Fi gets its waves at the signal strengths where Android has its steps: -77, -66 and -55 dBm | `crates/platform/src/network.rs` |
| A Wi-Fi sign-in can be included with its user name. Each network has its own encrypted file, so the owner can remove one with a text editor and `rm`. The owner asked for this on 28 December 2026 | [Profiles](PROFILES.md#wi-fi-sign-ins) |
| Disks are encrypted by default. Secure Boot has to be off, and dual boot isn't supported | [Installer](INSTALLER.md#installing) |
| disko lays out disks | [Installer](INSTALLER.md#installing) |
| The offline image carries the tools to build the last parts | [Below](#building-on-the-spot-offline) |
| The lightweight image keeps its download in the free space of the USB drive | [Installer](INSTALLER.md#building-the-images) |
| An offline image also starts from memory, out of another Linux and without a USB drive | [Installer](INSTALLER.md#without-a-usb-drive) |
| The demo in the browser is a picture of the desktop that clicks, and says that it is one. Its **Install Doma** leads to the app, and what you set up there comes along | [Roadmap](ROADMAP.md#m9-one-click-to-doma) |
| Doma's own image has Doma, Firefox and the drivers. Printing comes over the network when it is wanted, and Doma's programs stay separate ones | [Installer](INSTALLER.md#building-the-images) |
| Whoever has another Linux gets Doma with a small app that they download and open: no USB drive, no terminal. First as `.deb` and as one file for all others (AppImage), because a double-click on an `.rpm` fails in Fedora 45, and later maybe for Windows | [Installer](INSTALLER.md#try-doma-the-app) |
| Try Doma is a wizard, as in Windows 2000, and not one page with one button. The owner chose that on 27 December 2026 | [Design](DESIGN.md#try-doma) |
| Try Doma knows one image by its checksum. There is no key that somebody could lose or steal, and each image has an app of its own. This and the two kinds of files were recommended and built in the night to 28 December 2026. The owner hasn't said anything about them yet | [Installer](INSTALLER.md#try-doma-the-app) |
| Any Linux with Nix can be used to develop Doma. It is a workbench, not a supported platform | [Development](DEVELOPMENT.md#what-you-need) |
| The first thing built is a window with folders on a virtual screen, together with its tests | [Roadmap](ROADMAP.md#m1-one-window) |
| No CI on GitHub. `nix run .#check` on your own computer checks everything | [Roadmap](ROADMAP.md#the-milestones) |

## Reasons and details

### What the toolkit is built from

Doma draws its interface with a toolkit of its own. The parts that are the same in every toolkit, such as line breaking or the Wayland protocol, come from existing libraries.

| Part | Library | Why |
| --- | --- | --- |
| Talking to the compositor | [smithay-client-toolkit](https://github.com/Smithay/client-toolkit) | From the makers of Smithay |
| Layout | [Taffy](https://github.com/DioxusLabs/taffy) | Flexbox and grid, already used by Zed, Slint and Bevy |
| Text | [Parley](https://github.com/linebender/parley) | Font fallback, shaping and line layout |
| Drawing | [Vello CPU](https://github.com/linebender/vello) | Needs no graphics card, so it works in every VM, and an app doesn't have to load a graphics driver. A renderer for graphics cards can follow when measurements ask for it |
| Describing controls | [AccessKit](https://github.com/AccessKit/accesskit) | Has a field for IDs that tests can look up, and connects to screen readers |

*Checked on 24 December 2026. All five had a release in the second half of the year and can be used in an MIT project.*

**The trial in M0:** under Nix, start a headless compositor without a graphics card and open one window with a line of text and a button. Find the button by its ID and click it. Capture the window twice and compare the pictures. Then compare its memory, start-up time and time per frame with the [budgets](PERFORMANCE.md#budgets), also at 5120 × 2160, the size of the first computer's display. If a library gets in the way, replace that one.

### Small settings skip the build

Everything you set up is in the profile. It takes effect in one of two ways:

| | Through a [build](ARCHITECTURE.md#what-goes-through-a-build) | Straight from the file |
| --- | --- | --- |
| Which settings | Services, drivers, the kernel, your account and stored passwords | Wallpaper, shortcuts, night light, display layout, kept folders, files in the repository, and how long earlier versions stay |
| Why | Something in the system has to be set up | Doma only has to know the value |
| When it shows | Once the build is done and you activate it | At once |

Apps went through a build, too, until the [app layer](ARCHITECTURE.md#the-app-layer) came. They have a way of their own now: Nix makes a set of them, but no system.

Nix could have handled the small settings too. That would have been less code, because [Impermanence](https://github.com/nix-community/impermanence) can mount kept folders. Two things spoke against it:

- **Every small change would start a build.** Nix reuses whatever stays the same, but it has to read the whole configuration again each time. One user [measured about 12 seconds](https://discourse.nixos.org/t/nixos-rebuild-switch-takes-10-seconds/46462) for a small change.
- **An older system wouldn't know about folders you kept later.** Boot one after a bad update, and such a folder would look empty.

**The catch:** a system alone doesn't know which wallpaper belongs to it. So an entry in the boot menu names a commit, and Doma [puts the settings of that commit in place](ARCHITECTURE.md#from-the-menu-before-the-start) when the computer starts. And the program that mounts kept folders, the [folder helper](ARCHITECTURE.md#the-pieces), is Doma's own. It runs as root and works from a list the user can edit, so it must check every path.

### How the root is reset

Each boot starts with a new, empty Btrfs subvolume. [Impermanence](https://github.com/nix-community/impermanence#system-setup) also describes a root in memory, but there a large download can fill the memory, and a crash loses everything that wasn't kept yet.

The previous roots stay for a while, 7 days unless you change it, so a folder you forgot to keep can be restored. Keeping a large folder is also quick, because Btrfs can [share the data](https://btrfs.readthedocs.io/en/latest/Reflink.html) between two subvolumes instead of copying it.

**The catch:** temporary files stay on the disk for those days. Doma has to say so, and offer to erase them now.

**Get this right:** count the days from the boot that replaced a root. The script in Impermanence's documentation counts from when the root was created. After a week without a restart, it would erase the previous root at once.

### No code in a profile

NixOS configurations are usually flakes, and a flake is a program. If a profile brought its own `flake.nix`, reading it would mean running the code of whoever wrote to the repository last.

So a profile holds TOML, assets and a `flake.lock`. Doma generates the small flake that reads them, with Doma itself as one of its inputs. Nix can build a flake with a [lock file from elsewhere](https://nix.dev/manual/nix/stable/command-ref/new-cli/nix3-build.html) (`--reference-lock-file`), so the profile still pins every version, including Doma's.

**The catch:** a profile can't add a NixOS module. Whoever needs one runs their own Doma build.

### One private repository

Your profile repository gets every commit. It holds your setup, your hardware, your included files, your encrypted secrets and the whole history, so nobody else should see it. Any Git host will do, and Doma doesn't have to run a service.

Versions 0.1 and 0.2 could also have a second, public repository for what somebody wanted to share. A profile that still names one loads as before, and Doma passes over the line.

### The first computers

| | Hardware | What it tests |
| --- | --- | --- |
| 1. The owner's desktop PC | AMD Ryzen 7 7700X, Radeon RX 9070 series, two displays, one of them at 5120 × 2160 and up to 120 Hz | A very large display, several displays, a strong graphics card |
| 2. Lenovo ThinkPad T460s | A laptop from 2016 with a dual-core Intel processor and Intel graphics | Little power, battery, sleep, docking. If Doma is fast here, it is fast |

Both start with UEFI, and both have graphics with open drivers. [Some T460s models](https://psref.lenovo.com/syspool/Sys/PDF/ThinkPad/ThinkPad_T460s/ThinkPad_T460s_Spec.PDF) also have an NVIDIA chip, which Doma leaves unused. NVIDIA support can wait. The PC has a single drive and dual boot isn't supported, so installing Doma there needs a second drive or replaces what is on it.

### Building on the spot, offline

Disk IDs and drivers are known only once the installer runs, so a few small parts of the system have to be built on the destination. Without a network, the tools to build them must be on the drive. The [installer test of nixpkgs](https://github.com/NixOS/nixpkgs/blob/master/nixos/tests/installer.nix) has the same problem and keeps a list of extra packages for it.

Doma keeps machine-specific settings in as few parts as possible and puts the tools for those parts on the image. No compiler is among them, because whatever has to be compiled is the same on every computer. Acceptance test 8 shows whether the list is complete.

## Filled in by these docs

These details needed a first value before anyone could write code. Nobody has reviewed them yet, so change them freely.

| Detail | Where |
| --- | --- |
| Who Doma is for, what it holds to and what it leaves out | [Vision](VISION.md#who-it-is-for) |
| The warning when strangers can read your private repository | [Design](DESIGN.md#control-panel) |
| The words on screen, taking the tick from **Keep after restart**, and how a visit in **History** works | [Design](DESIGN.md#words-on-screen) |
| **Cleared away**, where Explorer lists temporary files from earlier starts | [Design](DESIGN.md#explorer) |
| The keys for windows, and what a click on each sign in the tray opens | [Design](DESIGN.md#windows) |
| The signs in the marks of Terminal for root and another computer, and that a window without tabs has them in its menu bar | [Design](DESIGN.md#terminal) |
| That the journal keeps three months and 1 GB at most, and that what is left of crashes takes another 1 GB at most. Each could take 4 GB otherwise | [Design](DESIGN.md#event-viewer) |
| What counts as a key in a push, how many commits are looked at, and that a folder on this computer isn't | [Security](SECURITY.md#keys-in-a-push) |
| Doma Keys and 1Password: a look every 2 minutes while somebody is there, and nobody is there as soon as the screen saver covers the displays, though nothing else in Doma repeats, logins go there and nothing else, deleted here is archived there, more than 10 deletions, 20 passwords or 20 new logins in a day wait for a click, and an item in a shared vault never gets an entry that was here before | [Doma Keys](DOMA_KEYS.md#the-same-as-1password) |
| Doma Keys: a value asks even if you typed the command, two keys because a locked screen closes only one half, the names of its sockets and settings, and that nothing leaves the computer before the 24 words | [Doma Keys](DOMA_KEYS.md) |
| The window Security Settings: that it is one window for all pieces, its words, and that the days are typed | [Design](DESIGN.md#security-settings) |
| That the version before the current one always stays on the disk | [Design](DESIGN.md#history) |
| The key names in `doma.toml`, and the place and files of a profile repository | [Profiles](PROFILES.md#an-example) |
| The values for scope, storage and activation, and what a shortcut can do | [Profiles](PROFILES.md#three-questions-about-every-setting), [shortcuts](PROFILES.md#shortcuts) |
| Which folders can be kept, which ones a new profile keeps, and the rules for folders inside them | [Profiles](PROFILES.md#folders-to-keep) |
| The rules for included files, and where they are stored | [Profiles](PROFILES.md#files-in-your-repository) |
| **Earlier versions** in Explorer, and that History leaves files alone | [Design](DESIGN.md#explorer) |
| That Doma decrypts files itself, and that services such as Tailscale want a new sign-in after a new installation | [Security](SECURITY.md#secrets) |
| That a profile only says whether Tailscale is on and whether other devices may connect. Everything else about it stays with the computer | [Profiles](PROFILES.md#an-example) |
| How a profile is split into several files | [Profiles](PROFILES.md#imports-and-assets) |
| That a snapshot is for one computer, and leaves out its hardware settings | [Profiles](PROFILES.md#snapshots) |
| A folder for the computer in the profile, and the rules for putting files together | [Profiles](PROFILES.md#one-setup-for-one-computer) |
| When Doma looks for changes in the repository, the steps for getting them, and doing so without a click | [Architecture](ARCHITECTURE.md#getting-changes-from-your-repository) |
| That a computer whose place was taken gets nothing more from the repository, and that Doma notices it by the disks | [Architecture](ARCHITECTURE.md#getting-changes-from-your-repository) |
| Encrypting secrets again when a new installation takes the place of a computer | [Security](SECURITY.md#secrets) |
| That the folders in the Start menu are in the profile, with one entry for each app that isn't where Doma puts it | [Profiles](PROFILES.md#the-start-menu) |
| The key `[open-with]`, one line for each MIME type, and a list of its own for other programs | [Profiles](PROFILES.md#which-app-opens-a-file) |
| How Doma edits a profile, and what happens when its format changes | [Profiles](PROFILES.md#how-doma-edits-a-profile) |
| Which programs run as root, which NixOS services Doma builds on, how the pieces talk to each other, and Home Manager as a NixOS module | [Architecture](ARCHITECTURE.md#the-pieces) |
| What the toolkit has to get right from the start | [Architecture](ARCHITECTURE.md#the-toolkit) |
| What Doma provides for third-party apps, and that other panels and launchers can't plug in | [Architecture](ARCHITECTURE.md#third-party-apps) |
| How History moves the profile and the system, and what stays as it is | [Architecture](ARCHITECTURE.md#going-back-and-forth) |
| The app proxy, and the rules for replacing the desktop in place | [Architecture](ARCHITECTURE.md#replacing-the-desktop-in-place) |
| How a folder moves into persistent storage without losing a file, and what happens when a rule goes away | [Architecture](ARCHITECTURE.md#what-survives-a-restart) |
| That Nix gets the checked profile as JSON | [Architecture](ARCHITECTURE.md#what-nixos-does) |
| What must hold when something fails | [Architecture](ARCHITECTURE.md#when-something-fails) |
| The layout of the code | [Architecture](ARCHITECTURE.md#where-the-code-goes) |
| That installing, updating and `sudo` need no password either | [Security](SECURITY.md#no-passwords-after-sign-in) |
| Which settings a review lists first | [Security](SECURITY.md#sensitive-settings) |
| That a profile is checked against the schema of the build it was made with | [Installer](INSTALLER.md#getting-everything-back) |
| The `doma` commands and their options | [Development](DEVELOPMENT.md#the-commands) |
| How third-party apps are tested, and how cases and fixtures are stored | [Testing](TESTING.md#what-gets-tested) |
| The numbers in the performance budgets | [Performance](PERFORMANCE.md#budgets) |
| How the app layer works inside: one set for all apps, one link that you own, a maker in each system, and a job for each app | [Architecture](ARCHITECTURE.md#the-app-layer) |
| Which apps stay a part of the system, and that Software says so with a sentence of its own | [Architecture](ARCHITECTURE.md#apps-that-need-a-part-of-the-system) |
| That a new app comes at the version of the running system while an update waits, and that an app that can't be had for the new one keeps **Activate** from switching | [Architecture](ARCHITECTURE.md#which-version-an-app-has) |
| How long a set of apps stays on the disk | [Architecture](ARCHITECTURE.md#how-long-a-set-stays) |
| That a program from outside Doma has to ask before an app comes or goes, and that an edit by hand doesn't | [Security](SECURITY.md#who-may-install-an-app) |
| 3 seconds from **Install** to an app that can be opened | [Performance](PERFORMANCE.md#budgets) |
| The words that came with the app layer | [Design](DESIGN.md#words-on-screen) |
| How services and the remaining settings work without a build | [Fast changes](FAST_CHANGES.md#2-services-become-plain-switches) |
| That uncommitted changes have one entry of their own in the boot menu, which commits have none, and that the next start leads to the chosen version, too, once somebody has signed in | [Architecture](ARCHITECTURE.md#from-the-menu-before-the-start) |
| That an earlier Wi-Fi password or keyboard counts until then | [Architecture](ARCHITECTURE.md#from-the-menu-before-the-start) |
| What happens if a chosen version can't be reached. The computer starts in any case | [Architecture](ARCHITECTURE.md#when-something-fails) |
| How app isolation works | [Below](#app-isolation) |
| What could take the place of each C library, in what order, and what stays C | [Pure Rust](PURE_RUST.md) |
| Acceptance tests 14 to 33 | [Testing](TESTING.md#proposed-additions) |
| What follows the design in milestone 0, and the order from milestone 4 on | [Roadmap](ROADMAP.md#the-milestones) |

### App isolation

**The agent decided all of this in the night of 29 December 2026, while the owner slept.** The owner settled six points on the same day, and they are [above](#the-product) now. The rest hasn't been agreed to yet. The windows that the owner chose are in [App isolation](APP_ISOLATION.md#the-windows).

| Proposed | Why | Where |
| --- | --- | --- |
| **Allow everything means no room at all,** and so does **Yes** in every row of the first window | It works as before, and nothing in between can break | [The first start](APP_ISOLATION.md#the-first-start-of-an-app) |
| **A browser from nixpkgs starts with Internet on Yes** | It is there for the internet, and would ask for every address of every page | [The first start](APP_ISOLATION.md#the-first-start-of-an-app) |
| **After a no, a folder is an error and never empty** | Programs that make two folders the same would delete what they don't see | [Files](APP_ISOLATION_DESIGN.md#files) |
| **A second no counts for the folder, the site, all numbers or all devices at home** | No nagging. The owner didn't object to that rule, and what a second no counts for was open | [The rules](APP_ISOLATION.md#rules-for-the-questions) |
| **After three noes in a row, an app waits with its next question,** a minute at first and up to an hour | Nobody should say yes only to have quiet | [The rules](APP_ISOLATION.md#rules-for-the-questions) |
| **An app from Flathub is in the profile with its exact version. An app from a file isn't,** and Doma keeps a copy of the file | Flathub can be asked again for a version. Nobody knows whether a maker still has a file | [Where apps come from](APP_ISOLATION.md#where-apps-come-from) |
| **Software shows only those apps of Flathub that nixpkgs doesn't have,** and fetches the list with the first search | nixpkgs comes first, as the owner decided. Two lines for each app would be a question that few can answer | [From Flathub](APP_ISOLATION.md#from-flathub) |
| **What Flathub allows an app doesn't count** | 42 of its 100 most popular apps may read all of your files there. Only an app that says it needs no internet begins with **No** for that | [From Flathub](APP_ISOLATION.md#from-flathub) |
| **The VM has no sound, no graphics card and no way for files,** and **With internet** reaches nothing at home | The first three aren't built, and each would be one more way out of the machine. Devices at home are often without any protection of their own | [In a VM](APP_ISOLATION.md#in-a-vm) |
| **A question ends after 5 minutes,** with a no that nobody remembers | An app shouldn't hang for ever because you are away | [The rules](APP_ISOLATION.md#rules-for-the-questions) |
| **Files with a dot in front are never a question.** They aren't there for an app | An app that asks for `~/.ssh` in a hurry shouldn't get it with one click | [What an answer means](APP_ISOLATION.md#what-an-answer-means) |
| **There is no yes for all of Home in a question,** only in the app's properties | It would give away everything in passing | [The windows](APP_ISOLATION.md#windows-without-an-approved-picture) |
| **Don't open is the default for a link,** and the other questions have the smallest yes as default | A link can carry data out, and the other app has rights of its own | [The windows](APP_ISOLATION.md#windows-without-an-approved-picture) |
| **The windows without an approved picture:** folder, program from outside, link, screen, clipboard, the tab **General** and most of **App Permissions** | Each follows the closest picture | [The windows](APP_ISOLATION.md#windows-without-an-approved-picture) |
| **FUSE and not `fanotify`,** and nothing runs as root | `fanotify` doesn't see listing, renaming and deleting | [Files](APP_ISOLATION_DESIGN.md#files) |

### Protected files

**The agent decided this on 30 December 2026.** The owner chose [what it is](SECURITY_OPTIONS.md#a-protected-files) and its two pictures.

| Proposed | Why | Where |
| --- | --- | --- |
| **The kernel refuses by itself,** with BPF and not with `fanotify` | Nobody waits for a service, so nothing can hang. With `fanotify`, a program that waits for a new file wins the race | [Inside](PROTECTED_FILES.md#how-it-works-inside) |
| **Names of protected files stay visible,** and `~/.ssh/config`, `known_hosts` and public keys stay open | `ls`, Search and `ssh-copy-id` need them. Otherwise there would be a balloon for each look into a folder | [What is protected](PROTECTED_FILES.md#what-is-protected) |
| **Explorer may always.** A double-click there doesn't allow the app that opens | What you do in Explorer is your own hand. Any program can say that it is the one for a kind of file, and any can have Explorer open something | [The window](PROTECTED_FILES.md#the-window) |
| **A file that you pick in the file dialog is open to the app that asked,** until it ends | You have answered already, as with isolated apps. Otherwise Firefox would need all of Documents for one attachment | [The window](PROTECTED_FILES.md#the-window) |
| **Shells, languages and programs in your own folders are only allowed for 4 hours** | Others can use or change them, so for good would mean everybody | [When something is refused](PROTECTED_FILES.md#when-something-is-refused) |
| **A backup such as restic can be on the list,** with a sentence about what that means | Every program can use it to copy your keys. But at night nobody is there to click, and it is your computer | [When something is refused](PROTECTED_FILES.md#when-something-is-refused) |
| **The list is a file of its own in the profile, and going back in History leaves it as it is.** What it opens is asked about once | Otherwise each visit would open something or ask, and any program could write itself in there | [In your profile](PROTECTED_FILES.md#in-your-profile) |
| **The GitHub token says `~/.config/gh`,** where the picture has *the keyring* | `gh` keeps it in that file on most computers. The passwords of apps say *the app that saved it*, as in the picture, because Doma Keys looks after them now | [What it protects](PROTECTED_FILES.md) |
| **If the guard crashes, everything stays protected,** and after the next start of the computer it is open. Root can end it at any time | Nobody may be locked out, and no program may turn it off by making the guard crash | [What happens when](PROTECTED_FILES.md#what-happens-when) |
| **On a new computer, and right after the update that brings this, nothing is protected for some seconds,** until it is known which programs are the real ones. The same goes when Nix doesn't answer | Otherwise `ssh` and Firefox would be refused as well. From the second start on, it is known at once | [What happens when](PROTECTED_FILES.md#what-happens-when) |
| **Everything that root has installed counts as code of a program on the list,** and not only what that program needs | Firefox and Telegram load drivers for the graphics card and parts for other languages while they run. They would open nothing for a moment otherwise, and could take their files for gone | [Which program it is](PROTECTED_FILES.md#which-program-it-is) |
| **All places where a link has led stay protected,** until you take the line off the list | Any program can change a link. If only the last place counted, one command would open your keys after the next start | [The window](PROTECTED_FILES.md#the-window) |
| **A new version of an isolated app doesn't start while its files are protected and Nix doesn't answer** | Nobody can say whether it is the real one, and whoever holds up Nix would get in otherwise. While nothing is protected, every app starts | [Apps in rooms](PROTECTED_FILES.md#apps-in-rooms) |
| **Allow... is in Event Viewer, too** | Some refusals bring no balloon, such as `cp key ~/.ssh/`, and had no way to be allowed | [When something is refused](PROTECTED_FILES.md#when-something-is-refused) |

## To evaluate

**On trial** means that Doma uses it, it works in a VM, and the owner hasn't settled on it.

| Candidate | For | When |
| --- | --- | --- |
| [Crane](https://github.com/ipetkov/crane) | Building Doma's programs, and reusing compiled dependencies | On trial |
| [greetd](https://git.sr.ht/~kennylevinsen/greetd) | The login service beneath Doma's greeter | On trial |
| [AT-SPI](https://gnome.pages.gitlab.gnome.org/gtk/atspi2/index.html) | Reading the controls of third-party apps | M10 |
| [oo7](https://github.com/linux-credentials/oo7) | Reading the files that it has written, and the encryption between an app and the Secret Service | Its library is in use. [Doma Keys](DOMA_KEYS.md) has replaced its service, which only runs on in the session of the update |
| [nixos-anywhere](https://github.com/nix-community/nixos-anywhere) | Installing over the network | After M8 |
