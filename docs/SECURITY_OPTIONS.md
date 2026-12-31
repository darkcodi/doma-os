# Twelve ways to make Doma safer

**The owner chose these twelve on 30 December 2026, and all of them are built,** for version 0.3.0. With them, a bad crate or a confused agent can't open your keys and can't become root without your click. No real computer has run them yet. [Status](STATUS.md#twelve-pieces-of-security) says what was seen so far.

"We" are the agents that wrote this, and "you" is whoever uses Doma. The pictures are of the real windows, with made-up content. Only the window Packages in [C](#c-no-crate-younger-than-7-days) is a draft, because it isn't built. The hours are what we expected before the work began. How security works in Doma as a whole is in [Security](SECURITY.md).

| | Piece | Agent-hours | When |
| --- | --- | ---: | --- |
| A | [Protected files](#a-protected-files) | 12 | First night |
| B | [A window for `sudo`](#b-a-window-for-sudo) | 6 | First night |
| C | [No crate younger than 7 days](#c-no-crate-younger-than-7-days) | 1 | First night |
| E | [A daily look for known holes](#e-a-daily-look-for-known-holes) | 2 | First night |
| G | [Nothing starts by itself](#g-nothing-starts-by-itself) | 3 | First night |
| H | [A project that starts things](#h-a-project-that-starts-things) | 3 | First night |
| K | [A question before a risky paste](#k-a-question-before-a-risky-paste) | 1 | First night |
| L | [A key in a commit](#l-a-key-in-a-commit) | 1.5 | First night |
| O | [A tab that shows root](#o-a-tab-that-shows-root) | 2 | First night |
| F | [Doma Keys](#f-doma-keys) | 35 | Second night |
| J | [Was I hit?](#j-was-i-hit) | 3 | Second night |
| Q | [Keys that lie around](#q-keys-that-lie-around) | 5 | Second night |

The letters are from the longer first list, so some are missing.

## Hours and sums

An agent-hour is one hour of one agent, with tests and repairs, estimated from the pace of the two days before this page. The agents disagreed about some hours by a factor of three or four, and there the number is one in between. Several agents work side by side, so a night takes 8 to 10 hours. A and F are larger than that, but several agents can share them.

| When | Pieces | Agent-hours |
| --- | --- | ---: |
| First night | A, B, C, E, G, H, K, L and O | 31.5 |
| Second night | F, J and Q | 43 |
| **Both nights** | **All twelve** | **74.5** |

Everything that needs nothing from the second night comes first. [F](#f-doma-keys) needs [B](#b-a-window-for-sudo). [J](#j-was-i-hit) and [Q](#q-keys-that-lie-around) need [F](#f-doma-keys) for a part of what they do.

## First night

### A. Protected files

**12 agent-hours, first night**

**Built.** [Protected files](PROTECTED_FILES.md) says what it does and what it doesn't stop, and [Design](DESIGN.md#protected-files) has the windows.

<img src="images/security-options/protected-files.png" width="610" alt="The window Protected files: a list with what is protected, where it is, and the only programs that may open it. SSH keys may be opened by ssh, the GitHub token by gh, Firefox by Firefox, 1Password by 1Password, Telegram by Telegram, and the passwords of apps only by the app that saved them. A line below says that all other programs are refused and that your projects stay open">

<img src="images/security-options/refused-key.png" width="490" alt="A balloon: refused, your SSH keys. A build script of the project shop wanted to open ~/.ssh/id_ed25519, and Claude Code had started cargo there. The buttons are Show and Allow">

- **What:** Your SSH keys, the GitHub token, Firefox, 1Password, Telegram and the passwords of apps can be opened only by the programs on a short list. Every other program is refused: Claude Code, Codex, `cargo`, scripts, and whatever you install next year. A balloon says what was refused, and you can allow it there. You can protect more folders, such as Documents. It has a window of its own in Control Panel, and each folder has it as a tab in its properties.
- **You notice:** A balloon when a program is refused.
- **For:** The strongest piece here. It covers every program on the PC, however it was started, also what you start yourself in an open tab. A bad `build.rs` can't open your keys. Agents and builds work as they do today, because your projects stay open to all.
- **Against:** An allowed program can be used by others. An agent can't read your SSH key, but it can still run `git push`, and `gh auth token` simply prints the GitHub token. Only [F](#f-doma-keys) closes that. What you haven't protected stays open, such as an old `.env` in a project. [Q](#q-keys-that-lie-around) finds those. A program that is root gets around it, so it needs [B](#b-a-window-for-sudo).
- **The hours:** A rough guess, because nobody had tried it: a small part of Doma has to run as root and answer the kernel each time somebody opens a protected file. The passwords of apps come over the message bus and need a check of their own.
- **What turned out differently:** The GitHub token is in `~/.config/gh`, and not in the keyring. The passwords of apps are closed only together with [Doma Keys](#f-doma-keys), which gives each of them only to the app that saved it. Shells, `git` and the like can only be allowed for 4 hours, because every program can use them. The kernel decides alone, so nothing waits for an answer.
- **Before:** The first version of A was the other way round, a wall around a few programs that were named. The owner wanted a list of those that are allowed.

### B. A window for `sudo`

**6 agent-hours, first night**

**Built.** [Security](SECURITY.md#becoming-root) says how it works and what it doesn't stop, and [Design](DESIGN.md#a-program-that-wants-root) has the window.

<img src="images/security-options/root-question.png" width="438" alt="A window: Claude Code wants to run systemctl restart tailscaled as root. It names the folder and what started it, and offers Once or Everything it starts, for 15 minutes">

<img src="images/security-options/everything-as-root.png" width="760" alt="Event Viewer with the list As root: time, program, command, who started it, and the answer, which is Allowed once, No or Typed">

- **What:** As in [Olo](https://github.com/benmyles/olo). When a program wants root, you see the exact command, the folder and what started it. What you type yourself stays silent. A script counts as a program, also if you have started it. Event Viewer keeps a list.
- **You notice:** A few windows a day. For what you type yourself only if a file of your shell has changed, and once for each change.
- **For:** Today, every program you start can become root without a question. Everything else on this page is worth less as long as that's so.
- **Against:** Two of the 6 hours close the other doors to root, such as polkit and Doma's own helper. While you allow a program for 15 minutes, everything it starts has root without a question. That ends early if the program ends, and a second Claude Code in another tab has to ask for itself.
- **What turned out differently:** What Cargo, npm, pip or `make` start isn't covered by the 15 minutes of Claude Code and always asks for itself. `tmux`, `script` and `ssh` to the same computer count as programs, because others can type in there. A program that you type yourself can still turn into `sudo` without a trace, and nothing in Linux shows that. A line in `~/.bashrc` would have looked typed, too. So together with [G](#g-nothing-starts-by-itself), it asks if that file has changed since you signed in. Doma's own list of doors to root is in [Security](SECURITY.md#becoming-root). The window doesn't come from your session but from a service of root, so a program can't click in it by itself.
- **How often:** On 28 December, agents used `sudo` 59 times on the owner's PC, in two bursts. With the 15 minutes, that would probably have been a handful of windows.

### C. No crate younger than 7 days

**1 agent-hour, first night**

**Built.** How it works is in [Security](SECURITY.md#no-package-younger-than-7-days), and the setting in [Profiles](PROFILES.md#how-old-a-package-has-to-be).

<img src="images/security-options/cargo-holds-back.png" width="760" alt="Terminal: cargo update takes syn 3.0.10, because 3.0.13 was published 47 minutes ago. Asking for async-trait 0.1.95 by name ends with an error: the version is too new, published 4 days ago, the minimum age is 7 days">

<img src="images/security-options/packages.png" width="440" alt="The window Packages, which isn't built: take no package younger than 7 days, for Cargo, npm and pnpm, pip and uv, and 3 days for Nix packages. Below is a list of exceptions with zbus 6.10.0, which fixes a known hole">

- **What:** Cargo only takes versions that have been public for a week. npm and pip do the same, if you ever install them, and uv does in part.
- **You notice:** Almost nothing.
- **For:** Bad versions are usually found within hours. On 20 August, `arrayref`, a crate that Doma uses, was bad for 86 minutes. Doma never had that version: we looked through all 261 versions of its lock file.
- **Against:** Fixes wait a week, too, so they need an exception. `cargo install` ignores the setting.
- **What turned out differently:** Cargo has a setting for the age but no list of exceptions. So Doma's own `cargo` command lets them in, one version at a time. pnpm has a limit of its own of one day, and Doma leaves it at that: with seven days, pnpm refuses projects that already use something younger. The same setting for all of uv would do that to every project it has, so it only counts for `uv pip`.
- **What isn't built:** The window in the second picture, and the age of Nix packages. The exceptions are lines in your profile.

### E. A daily look for known holes

**2 agent-hours, first night**

**Built.** [Known holes](DESIGN.md#known-holes) shows it, and [Security](SECURITY.md#known-holes-in-packages) says what it can't do.

<img src="images/security-options/known-hole.png" width="478" alt="A balloon: a package you use has a known hole. zbus 6.8.0 in doma-os: one message can cut a program off from D-Bus or use up its memory. Fixed in 6.10.0. The buttons are Show, Copy for the agent and Ignore this one">

- **What:** Once a day, Doma compares the lock files of your projects with the public list of bad and broken crates ([RustSec](https://rustsec.org)). That is plain code without AI. The sentence in the balloon is the title of the entry in that list, which people have written.
- **You notice:** A balloon, only when there is one.
- **For:** It has already paid off: Doma uses `zbus` 6.8.0, which has two known holes, one of them published on the day this was written. 6.10.0 fixes both, and Doma [takes it on 5 January](STATUS.md#what-is-missing). **Copy for the agent** makes the repair one paste.
- **Against:** It only knows what somebody has reported, and can't tell whether your program ever uses the broken part.
- **What turned out differently:** The sentence is longer than in the first picture, because the title of the entry is. **Show** opens a small window with everything that was found, and `doma holes` shows it in a terminal. Projects with npm, pnpm, uv and pip are found and read, but the list has only Rust packages, so nothing is compared there yet.

### G. Nothing starts by itself

**3 agent-hours, first night**

**Built.** [Starts by Itself](DESIGN.md#starts-by-itself) shows the balloon and the page, and [Security](SECURITY.md#nothing-starts-by-itself) says how it works and what it doesn't stop.

<img src="images/security-options/started-by-itself.png" width="478" alt="A balloon: something wanted to start by itself. nix-update.service in your home folder isn't declared and was put away. The buttons are Show it and Allow">

- **What:** The immutable system that the owner had in mind. After a restart, only what your system declares or you have allowed can start from your home folder: services, shell files, programs in place of one of the system, hooks and servers of agents, settings of Git and Cargo that start something. Anything else is put away, and you're told.
- **You notice:** A balloon once in a while. If you change `~/.bashrc` by hand, it comes after the next restart, and until your click the version from before is back.
- **For:** A bad program is gone after a restart. The other half exists already: programs and system settings are read-only, and the rest of the system starts empty each time.
- **Against:** It stops nobody from stealing, only from staying. Files inside your projects aren't covered. A service that you make by hand needs a click after the next restart. What your profile starts counts as declared, so a program that changes your profile shows only under **Your changes**. And a program that you start by its own name can be replaced by another one.
- **Why not read-only folders:** Folders mounted read-only in the home folder were the owner's idea, too. We tried that: a program without any rights moved the mount aside and put its own file there. So this way instead.

### H. A project that starts things

**3 agent-hours, first night**

**Built.** [A new project](DESIGN.md#a-new-project) shows the window, and [Security](SECURITY.md#projects-of-somebody-else) says what it knows and what it can't block.

<img src="images/security-options/project-starts-things.png" width="438" alt="A window: the project shop starts programs by itself. When you run claude, git status or npm install, a script of the project starts, too, and each is named. AGENTS.md has 41 characters that you can't see, and Doma always blocks what git status would start here. The buttons are Show the files, Allow for this project and Block all">

- **What:** When you clone or open a project of somebody else, Doma shows which programs it would start without telling you, before that happens. Two settings, for Git and for Claude Code, are part of it. The scripts of npm and pnpm wait, too.
- **You notice:** A window, once for each new project that does this, and again if it brings something new. Many JavaScript projects have a harmless script for `npm install`, so for those the window is the rule. Git no longer opens a repository without a working folder just because you are in it.
- **For:** Fake job tests and several npm worms came this way. We tried one: a cloned project ran a command here as soon as something called `git status` in one of its folders. The setting for Git stops that.
- **Against:** It knows the usual places, not all of them. A `build.rs` still runs when you build. What Yarn and Bun start can't be blocked, and the window says so. If you don't answer, only Git, Claude Code, npm and pnpm hold back. For the others, a clone waits a minute. Claude Code itself still asks whether you trust a new folder, after our window.
- **What turned out differently:** Claude Code has no setting that switches off only what a project brings. It asks a program of ours at each start instead, and gets settings that do exactly that.

### K. A question before a risky paste

**1 agent-hour, first night**

**Built.** The picture is the finished window. [A paste into Terminal](SECURITY.md#a-paste-into-terminal) says what it finds and what it doesn't.

<img src="images/security-options/risky-paste.png" width="438" alt="A window of Terminal: this runs a program from the internet without showing it to you. It shows the command and its address, says that this isn't example.com and only looks like it, and that 3 hidden characters were left out. The buttons are Open the script, Paste and Cancel">

- **What:** Terminal asks before you paste something that downloads and runs a script, and leaves out hidden characters. It also asks if the command is hidden in `base64`, and shows what is in there.
- **You notice:** A question about once a week. If a paste isn't risky but had hidden characters in it, a small sign says how many, until the next key.
- **For:** Fake install pages work exactly like this. Look closely at the address in the picture: it isn't `example`. The window says that now, too, which wasn't planned.
- **Against:** You'll paste real ones, too, and click it away. Whoever knows how it works can write a command that it doesn't notice.
- **Where it doesn't ask:** In Claude Code, Vim and others that take a paste as a text and run nothing. The hidden characters are left out there, too.

### L. A key in a commit

**1.5 agent-hours, first night**

**Built.** [Keys in a push](SECURITY.md#keys-in-a-push) describes it, and the picture is the finished window.

<img src="images/security-options/key-in-a-commit.png" width="438" alt="A window before a push to GitHub: this commit has a key in it, in src/config.rs, line 12, on its way to a public repository. The buttons are Don't push, Show the line and Push anyway">

- **What:** Doma looks at what you're about to push and stops if there is a password or key in it. It looks at every commit that goes along, so a key that you took out again in a later one is found, too.
- **You notice:** A window, rarely. In the source of about 5,000 other projects, it found 17 different keys. Nine of them had been published on purpose, and eight were examples that look like real ones.
- **For:** Commits made with Claude Code leak keys about twice as often, says GitGuardian.
- **Against:** GitHub does that already for public repositories, so this mostly helps with private ones. An agent can go around it with `git push --no-verify`, and a key in a test can slip through.
- **What turned out differently:** After **Show the line**, the question becomes an ordinary window, because it would cover Notepad otherwise. Several keys are one window with a list.

### O. A tab that shows root

**2 agent-hours, first night**

**Built.** [Security](SECURITY.md#root-and-other-computers-in-terminal) says how it knows, and what it can't know.

<img src="images/security-options/root-tab.png" width="680" alt="Terminal with three tabs. The one that is root has a red mark with a # in it and a red line below the tabs, and the one on another computer has its name and a blue mark with an arrow">

- **What:** A tab that is root gets a red mark, and one on another computer gets its name and a color. A window without tabs has the same in its menu bar.
- **You notice:** The mark, each time you use root or SSH.
- **For:** In 2017, somebody at GitLab deleted the database on the wrong server.
- **Against:** Against mistakes, not against attackers. Inside of `tmux`, nobody can tell, and there is no mark.

## Second night

### F. Doma Keys

**35 agent-hours, second night**

**Built.** [Doma Keys](DOMA_KEYS.md) says what it does and what it can't, and [Design](DESIGN.md#doma-keys) has the windows.

<img src="images/security-options/doma-keys.png" width="760" alt="The window Doma Keys. At the left are all items, logins, SSH keys, tokens, projects and notes with their numbers, and Allowed now, Log, To look at and Deleted. The list shows what each entry is for, when it was used last and by whom. Below it is the login GitHub, with the tabs General, Who may use it, Used and Earlier values: its user name, its hidden password, a one-time code with a small clock, a passkey and the website">

<img src="images/security-options/key-question.png" width="438" alt="A window: Claude Code wants to push 3 commits to the branch fix-tray at GitHub. It names the key, which stays here, and what started it, and offers Once or Everything it starts, for 4 hours">

<img src="images/security-options/firefox-fill.png" width="620" alt="Firefox with a made-up sign-in page and a golden key in its toolbar. Below the field for the user name is a list. Its first line says For shop.example, then come two logins, New password and Open Doma Keys">

<img src="images/security-options/save-login.png" width="478" alt="A balloon: Save this login? sam-new at shop.example, in Doma Keys. Firefox fills it in next time. The buttons are Save and Not for this site">

<img src="images/security-options/doma-keys-log.png" width="760" alt="Doma Keys with the log: the time, the program, what it did, the entry it used, and the answer, such as Once, Until 17:40, Your click or Not allowed. Below is what the first line was about: 3 commits by Claude Code in shop, with the key PC">

- **What:** A full app for everything secret, as Olo Passwords and 1Password: logins, passkeys, one-time codes, SSH keys, tokens, the `.env` values of projects, and notes. It opens when you sign in to Doma and needs no second password. Your PC and laptop have the same entries, and 24 words on paper bring them back. An add-on fills in logins in Firefox and offers to save new ones. For programs, there's a window that asks, and a log of who used what.
- **You notice:** Up to two windows for each agent every 4 hours, one for pushing and one for `gh`, and a list at login fields. One agent makes 2 to 6 a day, three that work all day up to 12.
- **For:** It can replace 1Password on your computers, and takes over what you have there. `git push` and Git signing use a key without ever seeing it. It also closes what [A](#a-protected-files) leaves open: no program uses a key without your click.
- **Against:** There is no app for the phone, so there you still need 1Password. Passkeys aren't in 1Password's export, so you make them anew on each site. Mozilla has to sign each version of the add-on, which needs an account of the owner. A program that needs a token itself, such as `cargo publish`, still sees it.
- **Order:** It needs [B](#b-a-window-for-sudo), because root can open everything.
- **The hours:** We expected about 22,000 lines. Mail was built at about 900 lines an hour, which makes 25 hours, and 10 more were for attacks and for joining the parts. One of us said 89. It came to about 93,000 lines with its tests, and 17,000 of those are for 1Password alone.
- **What we decided:** The entries travel encrypted through your profile repository, and only if it is private. SSH keys go on working while the screen is locked, as long as a permission runs, so agents can work at night. The add-on fills in only after your click.
- **Instead of oo7:** Doma Keys also keeps the passwords of apps, which [oo7](https://github.com/linux-credentials/oo7) did before. It [takes them over](DOMA_KEYS.md#sign-in-lock-sign-out) at the first sign-in. The owner decided it on 30 December 2026.
- **With A:** [Protected files](#a-protected-files) stays standalone, as the owner decided on 30 December 2026. It protects more than keys and works also while Doma Keys is locked. The two share one log, the list **Allowed now** and the window that asks. Your SSH keys and the GitHub token can move into Doma Keys.
- **What turned out differently:** The owner asked for a version that stays the same as [1Password](DOMA_KEYS.md#the-same-as-1password), so 1Password stays on the phone, and Doma follows it. The list in Firefox has a first line, *For shop.example*. Until the 24 words are typed, no key leaves its file. A token of `gh` that ends after some hours can't move. Mozilla hasn't signed the add-on yet, so Firefox doesn't have it.

### J. Was I hit?

**3 agent-hours, second night**

**Built.** [Security](SECURITY.md#was-i-hit) says what it finds and what it can't know. The picture is a real one, with made-up projects.

<img src="images/security-options/was-i-hit.png" width="680" alt="Terminal: doma hit arrayref@0.3.10 answers Yes, with the project, the dates, who built it, what it could read and which keys to replace. A second question, about left-pad 9.9.9, is answered No, with where Doma looked and what it can't know">

- **What:** One command for the day when the news breaks. It looks through the lock files in Git's history, Cargo's cache, build folders, the reports of the build server, the Nix store and the programs in it.
- **You notice:** Something only when you ask.
- **For:** Yes or no in seconds, with the dates. The picture shows a yes. For the real Doma, the answer is no: the command says so, too.
- **Against:** A no is only as good as the traces. It can't know about deleted projects, emptied caches, containers and other computers, and it says that below each no.
- **What turned out differently:** Without [F](#f-doma-keys), it names the places of keys that a program could have read, such as `~/.config/gh/hosts.yml`. Who has built something is known for the build server from version 0.3.0 on. For a build without it, only the folder and the date are known.

### Q. Keys that lie around

**5 agent-hours, second night**

**Built.** [Security](SECURITY.md#keys-that-lie-around) says where it looks and what a move does, and [Design](DESIGN.md#keys-in-your-files) describes the window.

<img src="images/security-options/keys-in-files.png" width="540" alt="The window Keys in your files: Doma found 4 keys that every program can read, an AWS key, a Cargo token, a Google key and an old SSH key, each with its place and date. A line says what a move changes. The buttons are Move into Doma Keys, Protect the file, Don't warn again and Close">

- **What:** Doma looks for keys and tokens in your files and shows them. For each, you choose: move it into [Doma Keys](#f-doma-keys), or protect the file ([A](#a-protected-files)), so that only the programs you name can open it.
- **You notice:** A balloon once, two days after the start or the update, then only for new ones. It opens the window.
- **For:** It finds the ones you've forgotten, such as an old `.env`. That is the gap [A](#a-protected-files) leaves open. Protecting works for every kind of key, also when a program wants its key in a certain file.
- **Against:** Moving takes most of the 5 hours, because each kind has to be moved in its own way. Some kinds can't move at all, such as those in `.netrc`, `~/.kube/config` and `gcloud`: their programs only read the file. For npm, PyPI, Hetzner and `.env`, you start the program with `doma keys run` afterwards. A protected `.env` is still open to everything that an allowed program starts.
- **Order:** Finding and protecting comes first and needs only [A](#a-protected-files). Moving needs [F](#f-doma-keys).

## What stays open after both nights

- **A bad program** can still read what you haven't protected, and send it away.
- **Your source code.** Agents and builds have to see it, and the internet stays open.
- **A bad version that nobody notices for more than a week.** It still can't open your keys.
- **Somebody who writes an attack for Doma itself.** That would take the big wall that the owner doesn't want, and we agree.
- **A wrong `rm -rf` by an agent.** What isn't in Git or on GitHub is gone.

## Already out

The owner has ruled these out, so they aren't among the options:

- Signed releases.
- Limits on pushing to `main`.
- Building or switching only from signed versions.
- The crazy ideas of the earlier, long security proposition. This page takes its place, and that text stays in Git's history.

**The fixed limits of Doma's own apps** are a separate matter and already built. [Security](SECURITY.md#domas-own-apps) describes them.
