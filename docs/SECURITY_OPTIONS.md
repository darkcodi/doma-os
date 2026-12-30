# Security options: twenty ways to make Doma safer

This page has 20 options for making Doma safer, from A to T, written for the owner to choose from. **On 30 December 2026, nothing here is chosen or built yet.** We would build A to E in one night and F to J in the next. After that, a bad crate or a confused agent can't read your keys, can't become root without your click, and can't delete your files for good.

"We" are the agents that wrote this, and "you" is whoever uses Doma. The pictures are drafts, not finished Doma: Doma's own code drew them, with made-up content. How security works in Doma so far is in [Security](SECURITY.md).

| | Option | Agent-hours | When |
| --- | --- | ---: | --- |
| A | [Protected files](#a-protected-files) | 12 | First night |
| B | [A window for `sudo`](#b-a-window-for-sudo) | 6 | First night |
| C | [No crate younger than 7 days](#c-no-crate-younger-than-7-days) | 1 | First night |
| D | [Old versions that no program can delete](#d-old-versions-that-no-program-can-delete) | 7 | First night |
| E | [A daily look for known holes](#e-a-daily-look-for-known-holes) | 2 | First night |
| F | [Doma Keys](#f-doma-keys) | 35 | Second night |
| G | [Nothing starts by itself](#g-nothing-starts-by-itself) | 3 | Second night |
| H | [A project that starts things](#h-a-project-that-starts-things) | 3 | Second night |
| I | [New crate that runs code while building](#i-new-crate-that-runs-code-while-building) | 1 | Second night |
| J | [Was I hit?](#j-was-i-hit) | 3 | Second night |
| K | [A question before a risky paste](#k-a-question-before-a-risky-paste) | 1 | Later |
| L | [A key in a commit](#l-a-key-in-a-commit) | 1.5 | Later |
| M | [Isolate Firefox, Telegram and Bambu Studio](#m-isolate-firefox-telegram-and-bambu-studio) | 6 | Later |
| N | [Agents in the tray](#n-agents-in-the-tray) | 2 | Later |
| O | [A tab that shows root](#o-a-tab-that-shows-root) | 2 | Later |
| P | [Switch off unused parts of the kernel](#p-switch-off-unused-parts-of-the-kernel) | 2.5 | Later |
| Q | [Keys that lie around](#q-keys-that-lie-around) | 5 | Later |
| R | [A second model that watches the agent](#r-a-second-model-that-watches-the-agent) | 0.5 | Skip |
| S | [Who talks to whom](#s-who-talks-to-whom) | 12 | Skip |
| T | [News from your GitHub account](#t-news-from-your-github-account) | 1 | Skip |

## Hours and sums

An agent-hour is one hour of one agent, with tests and repairs, estimated from the pace of the two days before this page. The agents disagreed about some hours by a factor of three or four, and there the number is one in between. Several agents work side by side, so a night takes 8 to 10 hours. A and F are larger than that, but several agents can share them.

| When | Options | Agent-hours |
| --- | --- | ---: |
| First night | A to E | 28 |
| Second night | F to J | 45 |
| **Both nights** | **A to J** | **73** |
| Good, but later | K to Q | 20 |
| Skip | R to T | 13.5 |
| Everything | A to T | 106.5 |

Some options also come in another size:

| Option | As listed | Other size | Then |
| --- | ---: | --- | ---: |
| C. No crate younger than 7 days | 1 | With a window for the setting and its exceptions | 5 |
| D. Old versions that no program can delete | 7 | Without saying who deleted the files | 5 |
| H. A project that starts things | 3 | Only the two settings, for Git and for Claude Code | 1 |
| J. Was I hit? | 3 | Without who built it and which keys to replace | 1.5 |
| Q. Keys that lie around | 5 | Only finding and protecting, without moving | 2 |
| S. Who talks to whom | 12 | For isolated apps only | 6 |

We would put the two settings of H into the first night. Then the nights have 29 and 44 agent-hours.

## First night

### A. Protected files

**12 agent-hours, first night**

<img src="images/security-options/protected-files.png" width="610" alt="The window Protected files: a list with what is protected, where it is, and the only programs that may open it. SSH keys may be opened by ssh, the GitHub token by gh, Firefox by Firefox, 1Password by 1Password, Telegram by Telegram, and the passwords of apps by the app that saved them. A line below says that all other programs are refused and that your projects stay open">

<img src="images/security-options/refused-key.png" width="478" alt="A balloon: refused, your SSH keys. A build script of the project shop wanted to open ~/.ssh/id_ed25519, and Claude Code had started cargo there. The buttons are Show and Allow">

- **What:** Your SSH keys, the GitHub token, Firefox, 1Password, Telegram and the passwords of apps can be opened only by the programs on a short list. Every other program is refused: Claude Code, Codex, `cargo`, scripts, and whatever you install next year. A balloon says what was refused, and you can allow it there. You can protect more folders, such as Documents. It has a window of its own in Control Panel, and each folder has it as a tab in its properties.
- **You notice:** A balloon when a program is refused.
- **For:** The strongest piece here. It covers every program on the PC, however it was started, also what you start yourself in an open tab. A bad `build.rs` can't open your keys. Agents and builds work as they do today, because your projects stay open to all.
- **Against:** An allowed program can be used by others. An agent can't read your SSH key, but it can still run `git push`, and `gh auth token` simply prints the GitHub token. Only [F](#f-doma-keys) closes that. What you haven't protected stays open, such as an old `.env` in a project. [Q](#q-keys-that-lie-around) finds those. A program that is root gets around it, so it needs [B](#b-a-window-for-sudo).
- **Would we take it:** Yes, first. The 12 hours are a rough guess, because nobody has tried it: a small part of Doma has to run as root and answer the kernel each time somebody opens a protected file. The passwords of apps come over the message bus and need a check of their own.
- **Before:** The first version of A was the other way round, a wall around a few programs that were named. The owner wanted a list of those that are allowed.

### B. A window for `sudo`

**6 agent-hours, first night**

<img src="images/security-options/root-question.png" width="438" alt="A window: Claude Code wants to run systemctl restart tailscaled as root. It names the folder and what started it, and offers Once or Everything it starts, for 15 minutes">

<img src="images/security-options/everything-as-root.png" width="760" alt="Event Viewer with the list As root: time, program, command, who started it, and the answer, which is Allowed once, No or Typed">

- **What:** As in [Olo](https://github.com/benmyles/olo). When a program wants root, you see the exact command, the folder and what started it. What you type yourself stays silent. A script counts as a program, also if you have started it. Event Viewer keeps a list.
- **You notice:** A few windows a day, never for what you type yourself.
- **For:** Today, every program you start can become root without a question. Everything else on this page is worth less as long as that's so.
- **Against:** Two of the 6 hours close the other doors to root, such as polkit and Doma's own helper. While you allow a program for 15 minutes, everything it starts has root without a question. That ends early if the program ends, and a second Claude Code in another tab has to ask for itself.
- **Would we take it:** Yes. On 28 December, agents used `sudo` 59 times on the owner's PC, in two bursts. With the 15 minutes, that would probably have been a handful of windows.

### C. No crate younger than 7 days

**1 agent-hour, first night**

<img src="images/security-options/cargo-holds-back.png" width="760" alt="Terminal: cargo update stays at arrayref 0.3.9, because 0.3.10 was published 41 minutes ago. Asking for 0.3.10 by name ends with an error: the version is too new, the minimum age is 7 days">

<img src="images/security-options/packages.png" width="440" alt="The window Packages: take no package younger than 7 days, for Cargo, npm and pnpm, pip and uv, and 3 days for Nix packages. Below is a list of exceptions with zbus 6.10.0, which fixes a known hole">

- **What:** Cargo only takes versions that have been public for a week. The same setting covers npm, pip and uv, if you ever install them.
- **You notice:** Almost nothing.
- **For:** Bad versions are usually found within hours. On 20 August, `arrayref`, a crate that Doma uses, was bad for 86 minutes. Doma never had that version: we looked through all 261 versions of its lock file.
- **Against:** Fixes wait a week, too, so they need an exception. `cargo install` ignores the setting.
- **Would we take it:** Yes. One hour is the setting, with exceptions in a file. The window in the second picture is 4 more, and we'd leave it out for now.

### D. Old versions that no program can delete

**7 agent-hours, first night**

<img src="images/security-options/earlier-versions.png" width="412" alt="Properties of the folder shop, tab Earlier versions. The newest of five is from today 14:31, before Claude Code deleted 212 files. The buttons are Open, Copy and Restore">

- **What:** Doma keeps a snapshot of your files every hour while you work, for a day, and one for each day of the last week. You get a folder back in its properties.
- **You notice:** Nothing, until you need it.
- **For:** The answer to an agent's wrong `rm -rf`, which is more likely than any attack. Snapshots take almost no space until something changes.
- **Against:** It doesn't stop theft. `/tmp` isn't in it. Once an hour, a timer wakes up while Terminal is open, and Doma otherwise has none. Without [B](#b-a-window-for-sudo), a program could still become root and delete the snapshots. Saying who deleted the files, as in the picture, is 2 of the 7 hours.
- **Would we take it:** Yes.

### E. A daily look for known holes

**2 agent-hours, first night**

<img src="images/security-options/known-hole.png" width="478" alt="A balloon: a package you use has a known hole. zbus 6.8.0 in doma-os, fixed in 6.10.0. The buttons are Show, Copy for the agent and Ignore this one">

- **What:** Once a day, Doma compares the lock files of your projects with the public list of bad and broken crates ([RustSec](https://rustsec.org)). That is plain code without AI. The sentence in the balloon is the title of the entry in that list, which people have written.
- **You notice:** A balloon, only when there is one.
- **For:** It has already paid off: Doma uses `zbus` 6.8.0, which has two known holes, one of them published on the day this was written. 6.10.0 fixes both, and Doma [takes it on 5 January](STATUS.md#what-is-missing).
- **Against:** It only knows what somebody has reported, and can't tell whether your program ever uses the broken part.
- **Would we take it:** Yes. **Copy for the agent** makes the repair one paste.

## Second night

### F. Doma Keys

**35 agent-hours, second night**

<img src="images/security-options/doma-keys.png" width="760" alt="The window Doma Keys. At the left are all items, logins, SSH keys, tokens, projects and notes with their numbers, and Allowed now, Log, To look at and Deleted. The list shows what each entry is for, when it was used last and by whom. Below it is the login GitHub, with the tabs General, Who may use it, Used and Earlier values: its user name, its hidden password, a one-time code with a small clock, a passkey and the website">

<img src="images/security-options/key-question.png" width="438" alt="A window: Claude Code wants to push 3 commits to the branch fix-tray at GitHub. It names the key, which stays here, and what started it, and offers Once or Everything it starts, for 4 hours">

<img src="images/security-options/firefox-fill.png" width="620" alt="Firefox with a made-up sign-in page and a golden key in its toolbar. Below the field for the user name is a list with two logins, a passkey, New password and Open Doma Keys">

<img src="images/security-options/save-login.png" width="478" alt="A balloon: Save this login? sam at npmjs.com, in Doma Keys. Firefox fills it in next time. The buttons are Save and Not for this site">

<img src="images/security-options/doma-keys-log.png" width="760" alt="Doma Keys with the log: the time, the program, what it did, the entry it used, and the answer, such as Once, Until 17:40, Your click or Not allowed. Below is what the first line was about: 3 commits by Claude Code in shop, with the key PC">

- **What:** A full app for everything secret, as Olo Passwords and 1Password: logins, passkeys, one-time codes, SSH keys, tokens, the `.env` values of projects, and notes. It opens when you sign in to Doma and needs no second password. Your PC and laptop have the same entries, and 24 words on paper bring them back. An add-on fills in logins in Firefox and offers to save new ones. For programs, there's a window that asks, and a log of who used what.
- **You notice:** 2 to 4 windows a day (a guess), and a list at login fields.
- **For:** It can replace 1Password on your computers, and takes over what you have there. `git push` and Git signing use a key without ever seeing it. It also closes what [A](#a-protected-files) leaves open: no program uses a key without your click.
- **Against:** There is no app for the phone, so there you'd still need 1Password. Passkeys aren't in 1Password's export, so you make them anew on each site. Mozilla has to sign each version of the add-on, which needs an account of the owner. A program that needs a token itself, such as `cargo publish`, still sees it.
- **Would we take it:** Yes, and it fills most of the second night. It needs [B](#b-a-window-for-sudo), because root can open everything. Keep 1Password until you trust it.
- **The hours:** We expect about 22,000 lines. Mail was built at about 900 lines an hour, which makes 25 hours, and 10 more are for attacks and for joining the parts. One of us says 89. Five agents side by side need about 10 hours for it.
- **Unless the owner says otherwise:** The entries travel encrypted through your profile repository, and only if it is private. SSH keys go on working while the screen is locked, as long as a permission runs, so agents can work at night. The add-on fills in only after your click.
- **Instead of oo7:** Doma Keys also keeps the passwords of apps, which [oo7](https://github.com/linux-credentials/oo7) does today. It takes them over, and then oo7 leaves Doma. The owner decided it on 30 December 2026.
- **With A:** [Protected files](#a-protected-files) stays standalone, as the owner decided on 30 December 2026. It protects more than keys and works also while Doma Keys is locked. The two share one log, the list **Allowed now** and the window that asks. Once Doma Keys is there, your SSH keys and the GitHub token move into it.
- **The look:** The owner chooses the details of the windows before it gets built.

### G. Nothing starts by itself

**3 agent-hours, second night**

<img src="images/security-options/started-by-itself.png" width="478" alt="A balloon: something wanted to start by itself. nix-update.service in your home folder isn't declared and was put away. The buttons are Show it and Allow">

- **What:** The immutable system that the owner had in mind. After a restart, only what your system declares can start: services, shell files, programs in the path, hooks of agents. Anything else is put away, and you're told.
- **You notice:** A balloon once in a while.
- **For:** A bad program is gone after a restart. The other half exists already: programs and system settings are read-only, and the rest of the system starts empty each time.
- **Against:** It stops nobody from stealing, only from staying. Files inside your projects aren't covered. A service that you make by hand has to be declared.
- **Would we take it:** Yes. Folders mounted read-only in the home folder were the owner's idea, too. We tried that: a program without any rights moved the mount aside and put its own file there. So this way instead.

### H. A project that starts things

**3 agent-hours, second night**

<img src="images/security-options/project-starts-things.png" width="438" alt="A window: the project shop starts programs by itself. When you run claude, git status or npm install, a script of the project starts, too, and each is named. AGENTS.md has 41 characters that you can't see. The buttons are Show the files, Allow for this project and Block all">

- **What:** When you clone or open a project of somebody else, Doma shows which programs it would start without telling you, before that happens. Two settings, for Git and for Claude Code, are part of it.
- **You notice:** A window, once for each new project that does this.
- **For:** Fake job tests and several npm worms came this way. We tried one: a cloned project ran a command here as soon as something called `git status` in one of its folders. One of the two settings stops that.
- **Against:** It knows the usual places, not all of them. A `build.rs` still runs when you build. Claude Code itself asks whether you trust a new folder, but names only the file and not the command. With `claude -p` it doesn't ask at all.
- **Would we take it:** Yes. The two settings alone are one hour, and we'd put them into the first night.

### I. New crate that runs code while building

**1 agent-hour, second night**

<img src="images/security-options/new-build-script.png" width="478" alt="A balloon: new in doma-os, a package that runs code while it builds. proc-macro1 came with a commit of Codex and is one letter from proc-macro2. The buttons are Show the commit and Fine">

- **What:** After a commit, Doma tells you when it brought a new crate with a build script, and when its name is one letter away from a known one.
- **You notice:** A balloon now and then, after a commit.
- **For:** This is how `arrayref` did it: through a new crate called `proc-macro1`. You see what your agents add, and only the part that matters.
- **Against:** By then it may have run already. About one in five crates has such a script, so you may see this almost daily while agents build a lot.
- **Would we take it:** Yes.

### J. Was I hit?

**3 agent-hours, second night**

<img src="images/security-options/was-i-hit.png" width="680" alt="Terminal: doma hit arrayref@0.3.10 answers Yes, with the project, the dates, who built it, what it could read and which keys to replace. A second question, about left-pad 9.9.9, is answered No">

- **What:** One command for the day when the news breaks. It looks through the lock files in Git's history, Cargo's cache and the Nix store.
- **You notice:** Something only when you ask.
- **For:** Yes or no in seconds, with the dates. The picture shows a yes. For the real Doma, the answer is no: we looked by hand.
- **Against:** It can only name the keys to replace once you have [F](#f-doma-keys). Without who built it and which keys, it's 1.5 hours.
- **Would we take it:** Yes, it's cheap.

## Good, but later

### K. A question before a risky paste

**1 agent-hour, later**

<img src="images/security-options/risky-paste.png" width="438" alt="A window of Terminal: this runs a program from the internet without showing it to you. It shows the command and its address, and says that 3 hidden characters were left out. The buttons are Open the script, Paste and Cancel">

- **What:** Terminal asks before you paste something that downloads and runs a script, and leaves out hidden characters.
- **You notice:** A question about once a week.
- **For:** Fake install pages work exactly like this. Look closely at the address in the picture: it isn't `example`.
- **Against:** You'll paste real ones, too, and click it away.
- **Would we take it:** Later, although it's only an hour. The owner reads what gets pasted.

### L. A key in a commit

**1.5 agent-hours, later**

<img src="images/security-options/key-in-a-commit.png" width="438" alt="A window before a push to GitHub: this commit has a key in it, in src/config.rs, line 12, on its way to a public repository. The buttons are Don't push, Show the line and Push anyway">

- **What:** Doma looks at what you're about to push and stops if there is a password or key in it.
- **You notice:** A window, rarely, and sometimes wrongly.
- **For:** Commits made with Claude Code leak keys about twice as often, says GitGuardian.
- **Against:** GitHub does that already for public repositories, so this mostly helps with private ones. An agent can go around it.
- **Would we take it:** Later.

### M. Isolate Firefox, Telegram and Bambu Studio

**6 agent-hours, later**

<img src="images/security-options/isolate-firefox.png" width="488" alt="Firefox Properties, tab Permissions. All permissions say Yes and are gray, because Firefox isn't isolated. Below is the button Isolate, and take its data along">

- **What:** Apps from before the update have no [isolation](APP_ISOLATION.md). This button gives them one and moves their data along, so you stay signed in.
- **You notice:** One evening of small questions.
- **For:** A hole in Firefox then no longer reaches your projects.
- **Against:** The riskiest move here, because it touches your real Firefox profile. 1Password can't be isolated, because it needs a part of the system.
- **Would we take it:** Later, when app isolation has run for a week or two.

### N. Agents in the tray

**2 agent-hours, later**

<img src="images/security-options/agents-in-the-tray.png" width="478" alt="A small window over the tray: three running agents, each with its project, its time and a button to pause it. Below are Pause all and Stop all">

- **What:** Which agents run, where, for how long, and how often they pushed. **Pause all** and **Stop all** are one click away.
- **You notice:** A small icon.
- **For:** Nice to have every day, not only for security.
- **Against:** It protects nothing by itself. Doma has to know the names of the agents, so a new one is missing until somebody adds it.
- **Would we take it:** Later, but we'd like to have it.

### O. A tab that shows root

**2 agent-hours, later**

<img src="images/security-options/root-tab.png" width="680" alt="Terminal with three tabs. The one that is root has a red mark and a red line below the tabs, and the one on another computer has its name and a blue mark">

- **What:** A tab that is root gets a red mark, and one on another computer gets its name and a color.
- **You notice:** The mark, each time you use root or SSH.
- **For:** In 2017, somebody at GitLab deleted the database on the wrong server.
- **Against:** Against mistakes, not against attackers.
- **Would we take it:** Later.

### P. Switch off unused parts of the kernel

**2.5 agent-hours, later**

<img src="images/security-options/kernel-parts.png" width="720" alt="Terminal: modprobe fails to load act_pedit. Then doma kernel says that 31 parts can't load because nobody here uses them, and lists the first four">

- **What:** Parts that nobody here uses can't be loaded anymore, such as old network protocols.
- **You notice:** Nothing.
- **For:** Several of the holes that gave a program root in 2026 were in such parts.
- **Against:** Some VPNs (IPsec, L2TP) and file servers need them. It doesn't help against holes in the core, such as the one from December.
- **Would we take it:** Later, but only with [B](#b-a-window-for-sudo). As long as `sudo` asks nothing, nobody needs a hole.

### Q. Keys that lie around

**5 agent-hours, later**

<img src="images/security-options/keys-in-files.png" width="540" alt="The window Keys in your files: Doma found 4 keys that every program can read, a Cargo token, an AWS key, a Google key and an old SSH key, each with its place and date. The buttons are Move into Doma Keys, Protect the file, Don't warn again and Close">

- **What:** Doma looks for keys and tokens in your files and shows them. For each, you choose: move it into [Doma Keys](#f-doma-keys), or protect the file ([A](#a-protected-files)), so that only the programs you name can open it.
- **You notice:** A window once, then only for new ones.
- **For:** It finds the ones you've forgotten, such as an old `.env`. That is the gap [A](#a-protected-files) leaves open. Protecting works for every kind of key, also when a program wants its key in a certain file.
- **Against:** Moving takes most of the 5 hours, because each kind has to be moved in its own way. A protected `.env` is still open to everything that an allowed program starts.
- **Would we take it:** Later. But the small version, only finding and protecting, is about 2 hours and needs only [A](#a-protected-files). We'd take that one as soon as A is there.

## We would skip these

### R. A second model that watches the agent

**0.5 agent-hours, skip**

<img src="images/security-options/second-model.png" width="680" alt="Terminal: the auto mode of Claude Code blocks a command that would reset the project and delete the folder next to it. The agent then keeps the changed files and leaves the other folder alone">

- **What:** The automatic mode of Claude Code and Codex, instead of the flag that skips all questions. A second model looks at risky actions and refuses some.
- **You notice:** It sometimes stops an agent.
- **For:** It's only a setting, and it catches some mistakes before they happen.
- **Against:** After several refusals, the agent waits for you, and a night can stand still.
- **Would we take it:** Not now. Protected files ([A](#a-protected-files)) and old versions ([D](#d-old-versions-that-no-program-can-delete)) cover most of it without ever stopping an agent. Try it for an evening if you're curious.

### S. Who talks to whom

**12 agent-hours, skip**

<img src="images/security-options/who-talks-to-whom.png" width="560" alt="The window Who talks to whom: a tree of apps and the addresses they talk to, with the time and how much was sent and received. One address of cargo is marked New today. A button blocks the chosen address">

- **What:** A live list of which program talks to which address, as in Little Snitch.
- **You notice:** Something only when you look.
- **For:** It fits the owner, who likes to see and control each address.
- **Against:** 12 hours for all programs, or 6 for isolated apps only, and those ask you about each address anyway.
- **Would we take it:** No. It's nice to look at, but it stops little for that much work.

### T. News from your GitHub account

**1 agent-hour, skip**

<img src="images/security-options/github-news.png" width="478" alt="A balloon: new on your GitHub account, a public repository called Shai-Hulud, made 3 minutes ago and not from this computer. The buttons are Open GitHub and It was me">

- **What:** A balloon when a public repository or an SSH key appears on your account that didn't come from this PC.
- **You notice:** A balloon, rarely.
- **For:** Several worms published stolen keys in the victim's own account.
- **Against:** It comes after the theft. To notice it within minutes, Doma would have to ask GitHub all the time, which [our own rules](PERFORMANCE.md) forbid.
- **Would we take it:** No. GitHub sends you a mail for new SSH keys already.

## What stays open after both nights

- **A bad program** can still read what you haven't protected, and send it away.
- **Your source code.** Agents and builds have to see it, and the internet stays open.
- **A bad version that nobody notices for more than a week.** It still can't open your keys.
- **Somebody who writes an attack for Doma itself.** That would take the big wall that the owner doesn't want, and we agree.

## Already out

The owner has ruled these out, so they aren't among the options:

- Signed releases.
- Limits on pushing to `main`.
- Building or switching only from signed versions.
- The crazy ideas of the earlier, long security proposition. This page takes its place, and that text stays in Git's history.

**The fixed limits of Doma's own apps** are a separate matter and already built. [Security](SECURITY.md#domas-own-apps) describes them.
