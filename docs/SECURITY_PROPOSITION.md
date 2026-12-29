# Security proposition

**This is a proposition and no plan.** Nothing in it is built or tested, and [Security](SECURITY.md) says what Doma really does. It is written to the owner of Doma, so "you" is the owner. The owner asked for it on 29 December 2026: a security system for one developer with many agents, sized for a team of one person and AI agents. Three AI agents each wrote a draft, one checked 24 claims at their sources, one tried to break the design, and one, the "I" in here, decided and wrote it.

It takes the place of a first version for regular people, which is in the history of this file. *Estimate* marks a guess. The sign ° marks a source that was only seen in a search summary. The windows show made-up cases.

## 1. In one page

Your computer has one user, many agents and hundreds of strangers' programs. Today all of them have the same rights: yours. A build script can read your SSH key, become root and push to GitHub, and nothing asks. Five rules end that.

1. **Declared or contained.** The computer itself runs only programs whose hash it knew before. Everything else runs in a *workshop*, a small virtual machine with its own Linux: npm, an agent, a script, whatever `cargo` has just made.
2. **Talk or run.** What fetches packages runs none of them. What compiles strangers' code has no internet.
3. **Acts, not keys.** No program gets a key. Doma itself pushes, signs and publishes, and shows you exactly *what*.
4. **Only the difference asks.** What is known passes. A question says what is new since last time.
5. **Everything is written down by its hash.** When a package turns out to be bad, one command says where it ran, what it could reach and which keys to replace.

- **The measure:** Up to 20 exact questions a day from agents and apps. Not one that says only *who*.
- **The price:** About 40 nights of agents to build it and 13 to read it (estimate), two hardware keys, and one evening of yours at GitHub.
- **The limit:** Bad code inside of a good program. If neither the system nor you notice it, it ships.

The first three steps take about six nights. After them, builds have no internet and no keys, no script becomes root unseen, and a stolen GitHub login reaches none of your computers.

## 2. Your nine points

| You said | What came of it |
| --- | --- |
| 1. Only for me | Everything that needs a company or other people is gone |
| 2. No scams | Helpers, banks and the day of waiting are gone |
| 3. Terminal, agents, builds, bad packages | That is the core now, parts 5 to 9 |
| 4. No accessibility | Gone, and written down in the repository |
| 5. I read prompts | They get more exact, not fewer. Apps go on asking for each address, file and program. I set one limit, in [part 10](#10-questions-for-somebody-who-reads-them) |
| 6. 1Password shows who, not what | True, and it can't do better by its design. [Part 9](#9-doma-keys) is our own answer |
| 7. Just me and you | Every step is sized in nights of agents. What nights can't buy is said, too |
| 8. Others, and crazy ideas | Parts 12 and 13. Your local model gets a fair trial |
| 9. Something special with Nix | Seven ideas in [part 11](#11-only-with-nix). This is where Doma can be ahead |

## 3. Who is after you

| Threat, worst first | Why you |
| --- | --- |
| 1. A trusted package gets a bad version | On 20 August 2026, somebody published [`arrayref` 0.3.10](https://blog.rust-lang.org/2026/08/20/supply-chain-attack-on-arrayref/) in the name of its real maintainer. It was online for 86 minutes. **Doma uses `arrayref` 0.3.9** |
| 2. Your own account or release is taken over | Other computers run what you publish. This year, a stolen login replaced files of existing releases at [Cemu](https://securitylabs.datadoghq.com/articles/backdoored-cemu-release-teampcp-supply-chain-campaign/) and [OVHcloud](https://thehackernews.com/2026/10/hackers-hijack-five-ovhcloud-cli.html). The bad Cemu was downloaded 19,897 times |
| 3. An agent obeys a stranger, or is just wrong | You run many, for hours, with their own questions switched off |
| 4. Code that nobody has read | Agents wrote 55,000 lines of app isolation in one night. I was one of them. That code guards your computer. No draft ranked it as a threat, and I do |
| 5. A tool of the trade turns bad | An editor extension, an MCP server, a skill. In April, even [Bitwarden's command line](https://research.jfrog.com/post/bitwarden-cli-hijack/) was hijacked on npm |
| 6. The browser is taken over | Its open session at GitHub is your most valuable one |
| 7. nixpkgs, its cache or Nix itself | Everything comes from there |
| 8. A hole in the Linux kernel | Mostly the second step of another attack |
| 9. The laptop is stolen | It travels |

**A number to remember:** 138 of the 654 crates that Doma gets from crates.io run code on your computer *while they are compiled*, as build scripts or macros. I counted them today.

**A fact that helps:** your code is mostly public. Nobody has to steal it. What needs protection is what you push, release and run, and your keys.

## 4. What stands open today

All of this was read in the code or in the settings of your PC. Nobody tried an attack. It needs no unknown hole. One bad build script is enough, without a single question:

1. It reads the GitHub token, a plain file in your home folder.
2. With it, it swaps a finished program in your releases. At GitHub, [one right covers both](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens): pushing code and changing releases.
3. Nix on your computers takes that program, because it accepts these two addresses without a signature (`?trusted=1`).

| Open | What it means | Closed in |
| --- | --- | --- |
| Finished programs aren't signed, and neither is the source | The chain above. Doma Update compares hashes, but whoever can push changes the hashes, too | Step 0 |
| Four doors to root | `sudo` asks nothing. polkit says yes to everything. **Doma's own helper** that switches systems obeys every program of yours, and a system can bring any code along. And a program can pose as a part of the desktop and **type into Terminal for you** | Step 1, all four together. One alone is worth nothing |
| Firefox has no room | Its session at GitHub is a file that every program can read | Step 2 |
| Keys are files | SSH key, GitHub token, the sign-ins of Claude and Codex | Step 3 |
| Your documents have no old versions | One wrong `rm -rf` of an agent is final | Step 0 |
| Every program may use the Nix daemon and `/dev/kvm` | Both had holes this year that lead to root. Your versions are repaired. The next hole will come | Step 6 |

The last two doors to root were found by the agent that attacked this design. No draft and no review of Doma had seen them.

## 5. House, workshops, box

![Workshops and boxes are virtual machines above a wall. Workshops reach the outside only through doors, and a box has no way out. Below the wall is the house](images/security-proposition/house.svg)

*Workshops talk, but only through doors. A box runs strangers' code, can't talk to anybody, and is thrown away after the job.*

| Place | What runs there | What it sees | Internet |
| --- | --- | --- | --- |
| House | Doma, and the system's own tools: `ls`, `rg`, `cp`, `systemctl` | All your files | None in a tab, so `cp ~/Downloads/a.zip .` just works and tells nobody. `ssh` and `scp` go through Doma Keys |
| Workshop | Agents, npm, Python, scripts, what you have just built | One project. Inside, everything is allowed: root, Docker, Nix | Through the doors |
| Box | `cargo build`, `cargo test`, build scripts, macros | The sources of this job, and packages by hash | **None** |
| App room | Firefox, Telegram, Bambu Studio | What you allowed | Each address is a question. A browser starts with Yes, as decided |

### Why a virtual machine for agents

This is where the drafts disagreed. Two want the rooms that Doma has for apps, one wants virtual machines. **I take the machine, and not only for security.** A strict room takes away what development needs: root, FUSE, namespaces, a Nix daemon. Doma's own tests need all four. Tools then fail in strange ways, and a wall that gets in the way is switched off. In a machine of its own, everything just works, and a hole in the kernel wins only that machine.

### A project lives in its workshop

Your project folder isn't shared with the house. If it were, a bad package could write a Git setting or an editor task into it, and the next `git status` on the house would run that *as you*. So Git, language server and tasks run inside. Explorer shows the folder through a door, as it shows a USB stick: you can copy files in and out, and nothing starts from there.

### Builds go into a box

**Doma has half of it already, and it is switched off.** The local build server gives builds a sandbox without internet, home folder or keys. It is one setting in Control Panel. It is the strongest protection against threat 1 that exists today, so step 0 switches it on.

Later the sandbox becomes a machine of its own, one for each job, and a release never shares one with an agent. Two things have to be solved there: rust-analyzer runs strangers' macros as long as an editor is open, so that part of it goes into the box. And a bad macro can plant entries in the shared cache of compiled crates. The names in that cache have to include every macro and build script that took part.

### The way back is built in

Nobody has measured this with a project like Doma. So box and workshop are measured together, over a whole round: edit, check, test, run. **If a round gets more than 15% slower than today, agents get rooms instead.** Doors, counter and keys stay the same. They don't care what stands behind them.

**The laptop** goes on as you decided: its files stay there, and the PC compiles. Its agents run on the PC, and Terminal shows them over Tailscale.

## 6. The life of a dependency

This is 20 August again, step by step. It is what this design is for.

|  | What happened | What Doma would have done |
| --- | --- | --- |
| The account | Somebody publishes as the real maintainer. The good versions before it are withdrawn, by one report in the same minute, so Cargo itself suggests the bad one | Nothing. This part is out of our reach |
| `cargo update` | An agent takes 0.3.10 | **The gate:** nothing younger than 7 days. It was gone after 86 minutes |
| The lock file | A new crate comes along, `proc-macro1` | **A question:** new name, one letter from a famous one, and `arrayref` never had a dependency before |
| The build | Its `build.rs` fetches a program and starts it | **The box:** no internet. A false one answers instead and writes down which address it wanted |
| The loot | Keys and passwords | The box has none. The workshop has none |
| The next day | Everybody asks: was I hit? | `doma where arrayref@0.3.10`: "It never got past the gate" |

    +- 2 crates change ------------------------------------ Seen by Doma -+
    | Codex wants to update dependencies in doma-os.                      |
    |                                                                     |
    | What   arrayref 0.3.9 -> 0.3.10, published 41 minutes ago           |
    |        proc-macro1 1.0.107, never seen on this computer             |
    | Who    Codex, task "icons", with cargo update                       |
    |                                                                     |
    | NEW    The first dependency of arrayref in ten years. It brings a   |
    |        build script. Its name is one letter from proc-macro2. Five  |
    |        older versions were withdrawn at the same time.              |
    |                                                                     |
    |              [ Keep 0.3.9 ]  [ Read the difference ]  [ Take it ]   |
    +---------------------------------------------------------------------+

*None of these facts needs an AI. All of them are in the registry or in the two archives.*

### Four layers, one after the other

1. **Age.** Seven days for crates, npm and PyPI, three for nixpkgs. Cargo can do it itself [since version 1.100](https://blog.rust-lang.org/2026/11/12/Rust-1.100.0/), which you have. It is off until somebody switches it on. Crates that come straight from Git have no date to trust, such as those of the compositor and Terminal. Their age counts from the day when Doma first saw them.
2. **The fact sheet.** The gate unpacks the old and the new version and compares, without running anything: new dependencies, a new build script, another publisher, the first use of the internet.
3. **Two readers.** Claude and a model of OpenAI each read every difference. They may only object, never approve. In a study with npm, the best model flagged [all 209 bad updates and 8 of 2,000 good ones](https://ldklab.github.io/assets/papers/raid25-llmdetection.pdf). But 163 of the 209 were near copies from one campaign, and slightly disguised code got past. So it is one layer and no wall.
4. **The behaviour lock.** `Cargo.lock` pins what a dependency *is*. This file pins what its build scripts and macros *do*: files, programs, addresses.

<!-- -->

      arrayref 0.3.9 -> 0.3.10
    + new dependency   proc-macro1, on crates.io since today
    + build.rs         new. The version before had none
    + build.rs         wants an address on the internet

Old and new run side by side in two boxes that are equal in everything else, and only the difference shows. Afterwards the record is committed. If a stranger's build script does something that isn't in it, the build stops, on any computer and for any agent. Your own crates are left out, because they change all night.

### Everything else that you depend on

| Source | Rule |
| --- | --- |
| npm, PyPI | Only in workshops, through the same gate. No install scripts |
| nixpkgs | Three days old. A repair for a hole in use gets through at once, by name |
| Claude Code, Codex | From nixpkgs, like everything else. Their own updaters have no way out |
| Skills, MCP servers | In your profile, with a hash, **their descriptions included**: the text itself can be the attack. A changed description is a new version, and you see the difference |
| Editor extensions | In the profile, with a hash. No updates by themselves |
| GitHub Actions | Doma has none, and that's good. The one that will come holds no secret |

**What is left:** a bad version that waits longer than a week, shows nothing in tests and gets past two readers. It becomes a part of your program and runs with *its* rights. So the programs that guard you get very few dependencies. The helper that switches systems as root brings 151 outside crates today. The goal for all root helpers together is 40.

## 7. Terminal and `sudo`

**The place has the rights, not the program.** On macOS, whoever allows Terminal allows every script in it. To allow `node` or `bash` means nothing, because everything is `node` or `bash`. So a tab belongs to a place, and a line above the prompt says which. No program can write into that line.

| Tab | When |
| --- | --- |
| House | Every new tab |
| Workshop | As soon as you `cd` into a project |
| Throwaway | You paste `curl … | sh`, and Terminal offers it with one key |
| Open | As today, with a red line. For GPUs, devices and the day when nothing else works. Doma counts how often you need it |

`doma may npm install` says what a command *would* get, without running it.

### `sudo`: what you saw is what runs

All three drafts came to the same idea, and I found nobody who has it. Doma owns the whole way from the key to the shell: the compositor, Terminal and the check in `sudo`. So it can compare.

1. When you press Return, Terminal remembers the line that stood on the screen. Lines that you called back with the arrow key or finished with Tab count, because you saw them. A pasted line doesn't.
2. `sudo` asks a [plug-in of ours](https://www.sudo.ws/docs/man/sudo_plugin.man/) before it starts anything. The plug-in gets the real command, with all links resolved.
3. **It runs at once, as today,** if both are the same *and* everything in the command belongs to the system or to root.
4. **Anything else is a question.** A script, an agent, a paste. Also `sudo ./install.sh` that you typed yourself, because a program may have changed that file a second ago.

<!-- -->

    +- Root ----------------------------------------------- Done by Doma -+
    | You want to run a script as root.                                   |
    |                                                                     |
    | What     sudo ./setup.sh in ~/Downloads/tool                        |
    | It does  14 lines. Copies 2 files, enables the service tool-helper  |
    | Who      you typed it, 2 seconds ago                                |
    |                                                                     |
    | NEW      setup.sh has never run here. It was changed 40 seconds     |
    |          ago, by node.                                              |
    |                                                                     |
    |                          [ Show the script ]  [ Once ]  [ No ]      |
    +---------------------------------------------------------------------+

*After a yes, exactly this file runs. If one byte changes in between, the yes is void.*

**"You typed it" has to be true.** So the same step also closes the other three doors to root: polkit, Doma's own helper, and the compositor, which has to check who poses as a part of the desktop and mark keys that no keyboard sent. In a workshop, `sudo` is free: root in there owns nothing.

## 8. Agents

**Your flags may stay.** `--dangerously-skip-permissions` is right, once the danger is outside. A question for each command is the weakest protection of all, and a wall inside of the agent's own program is in the wrong place. In July, researchers [got out of the sandboxes](https://www.pillar.security/blog/the-week-of-sandbox-escapes) of Cursor, Codex, Gemini CLI and Antigravity, mostly by writing a file that something outside later trusted.

So the rule is: **only commits come out of a workshop.** No settings, no hook, no folder that runs.

| Door | Lets through | Never |
| --- | --- | --- |
| Model | Claude and Codex with *your* account, and only the tools on the slip | Somebody else's key. In January, researchers showed how files leave through Anthropic's own address [with the attacker's key](https://simonwillison.net/2026/jan/14/claude-cowork-exfiltrates-files) |
| Packages | Reading, if old enough | Publishing |
| Nix | cache.nixos.org, and building inside of the workshop | Your computer's own Nix daemon |
| GitHub | Reading. Pushing to `agents/…` of this repository | `main`, tags, releases, gists, `.github/`, and **any token that isn't yours: that one is a thief's** |
| Web | Public project: open, with the names of all sites in the log. Private project: each site is a question | Your home network, this computer |

**The doors are the best target of all,** because they read what hostile machines send. So each workshop has its own reader, without rights and without keys, as Doma does it with pictures. A second, tiny process holds the key and takes only checked fields.

### Two things that no draft saw

- **The model's maker is a way out, too.** Through that one address, an agent can publish pages and use connectors to your mail or drive, with your account. A setting inside the workshop is no wall, because the agent is root there. So the door itself filters these tools.
- **A machine is as private as the most private thing in it.** The web is open because the project is public. As soon as a slip adds something private, such as your profile, each site becomes a question.

### A task starts with a slip

    +- New task: fix-tray ---------------------------------- Claude Code -+
    | What may it do until 08:00 without asking?                          |
    |                                                                     |
    | Works on       its own clone of doma-os (public)                    |
    | Builds         in boxes, up to 12 threads                           |
    | Reads          the web, crates.io, another public clone             |
    | Pushes to      agents/fix-tray, nothing else                        |
    | New crates     no, ask                                              |
    | Test machines  yes, started by the house, beside the workshop       |
    | Not in here    waits for you until the morning                      |
    |                                                                     |
    |                              [ Start ]  [ Change... ]  [ Cancel ]   |
    +---------------------------------------------------------------------+

- **An agent never waits.** It hears "not now, go on with something else". Its wishes stand in one list, and one answer can cover the same wish of five agents.
- **In the morning, one page for each task.** Files that run by themselves come first: `build.rs`, `Cargo.lock`, `flake.nix`, `AGENTS.md`, `nix/modules`. The rest is folded.
- **Only you move `main`.** The agent that manages, which is me today, merges in its workshop. The push waits at the counter for your click, also overnight.
- **Doma's own VM tests** would be machines inside of a machine, and that needs the part of KVM that broke twice this year. So the house starts them *beside* the workshop, from a finished image and with fixed options.

### The honest hole: Doma itself

For doma-os, a commit of an agent *is* the house a few hours later. One window for `main` stands in between, and last night's push would have shown 55,000 lines. Nobody reads that at a click. So:

- **Guard code goes on its own.** Changes to rooms, doors, keys and root helpers are a push of their own, apart from the rest.
- **A model of the other maker reads each of them, and can stop it.**
- **A budget:** at most 2,000 lines of guard code a night. What doesn't fit is too much to trust.
- **Every third night only reads,** shrinks and repairs.

### This very session, replayed

I took what you and your agents did here since last night and played it through. The left column is counted. The questions are my estimate.

| What the agents did | With this design | Questions |
| --- | --- | --- |
| Opened 334 web pages on 174 different sites, and searched 506 times | Open, because the project is public. In the log, with odd sites on top | 0 |
| Ran about 3,400 commands, by 36 agents | Free inside | 0 |
| Five copies of the repository beside each other, one build folder of 55 GB | Own clones, boxes with one cache | 0 |
| Tested whole systems in virtual machines | On the slip | 1 |
| Read your clone of Olo, and the list of apps in your profile | The first is public. The second isn't, so that task's web closes | 2 |
| Published private pages through Claude, 13 times | A tool that this task needed, on the slip | 1 |
| Uploaded finished programs, pushed `main` twice | A window each | 3 |
| Merged unfinished work into `main` by mistake, for two minutes | Not possible. Only the counter moves `main` | 0 |
| Asked for root | Never needed | 0 |

About seven questions for a night and a day, and each is worth reading. One for each site would have been 174, for nothing.

## 9. Doma Keys

You are right about 1Password. Its question for the command line shows [the account and the program](https://www.1password.dev/cli/app-integration-security/). One yes opens the *whole account* to this terminal and everything it starts, for up to 12 hours. In July, somebody asked for [the name of the item in the window](https://www.1password.community/developers-76/feature-request-per-item-authorization-with-item-names-in-the-prompt-25144). The wish was filed, without a promise.

**It can't do better, because it hands out the key.** Whoever has the text can do anything with it, so there is no "what" to show. The way out isn't a better window. It is to stop handing out keys.

### Three stamps

| Stamp | What it means |
| --- | --- |
| Done by Doma | Doma carries out the act itself. What you see is what happens. *Push, commit, release, root* |
| Seen by Doma | The program acts, and Doma sees the whole request and adds the key outside. `gh`, npm, API keys |
| Handed over | The program gets the real text. Doma can't know what comes next, and says so in red |

    +- Push to GitHub ------------------------------------- Done by Doma -+
    | Claude Code wants to push 3 commits.                                |
    |                                                                     |
    | What      3 commits, 12 files, +240 -31 lines                       |
    | Where to  github.com/darkcodi/doma-os, branch agents/fix-tray       |
    | With      key "doma-os write", which stays here                     |
    | Who       doma-os / agent 2, task "fix-tray", since 14:02           |
    |           it says: "Repair the size of the icon"                    |
    |                                                                     |
    | NEW       The first time that this task changes Cargo.lock. Two     |
    |           crates are new.                                           |
    |                                                                     |
    |                         [ Show changes ]  [ Push once ]  [ No ]     |
    +---------------------------------------------------------------------+

*What Doma knows and what the program claims stay apart. A tricked agent writes good reasons.*

### How it knows what

It depends on the protocol. An SSH agent learns the server ([OpenSSH](https://www.openssh.org/agent-restrict.html)), but not the repository or the command, because those come after the sign-in. So for Git, Doma has to **be** the client: `git push` gives its commits to the counter, and Doma sends exactly those. The name of a commit *is* the hash of its content, so nothing can change between the window and GitHub.

### How it is built

- **A service with an account of its own,** without internet. No program of yours can read its files or memory, and your click reaches it on a way that no program can use.
- **One file for each key and version,** in the ordinary format of [age](https://age-encryption.org/). Nothing is ever overwritten. **Your 24 recovery words and the standard program `age` open everything without Doma.** A test does exactly that with every build. So a mistake of ours can't lock you out.
- **No cryptography of our own.** age, rustls, OpenSSH and the security chip (TPM) do that.
- **SSH keys are born in the TPM** and can't leave it. Each computer has its own. To end those of a stolen laptop, your phone and GitHub are enough.
- **At GitHub, agents have an account of their own,** a private GitHub App. Its tokens [end after an hour and can be limited to one repository](https://docs.github.com/en/apps/creating-github-apps/authenticating-with-a-github-app/generating-an-installation-access-token-for-a-github-app). It never gets the right to change workflows, because a workflow can give itself the right to change releases.
- **What only a finger may do:** a release, a new recovery key, signing in at GitHub. That takes a hardware key. Such a key has no screen, so it can't show what you sign. Only Doma Keys may use it, the touch comes after its window, and one touch counts for one hash.
- **What you copy in a workshop stays in its tabs,** until you press the key for copying. Otherwise a program in there could swap what you are about to paste.

### And your passwords for websites?

All three drafts say: leave them with 1Password for now. I agree, although writing it would take only some nights. Olo's app has about 26,500 lines. What takes long is Firefox, passkeys, your phone, and the trust that nothing gets lost. **Doma Keys first, for everything that programs use.** After three months without a mistake, the same store can take over the websites. It is made for that.

One thing has to be tried early: once Firefox is in a room, the extension of 1Password probably can't talk to its app any more, and then you sign in to it in Firefox by itself.

Don't move the old keys over. They have been readable files for months. Make new ones, and end the old.

## 10. Questions for somebody who reads them

Your decision for apps stays: each address, file and program is a question of its own. For projects, the units are larger: a folder, a task, a package.

**My limit for you is 20 a day,** from agents and apps. What you start yourself doesn't count. Not because they annoy you: in a test, [people who were paid to look](https://claude.com/blog/auto-mode-default-in-claude-code) caught 17% of the dangerous commands at first, and 5% after 50 questions. The 21st is read worse, and it could be the real one. After 20, wishes only go to the list.

| Silent | In the log | A question | Always red |
| --- | --- | --- | --- |
| Everything inside a workshop | Push to `agents/…` | A new package name | A push to `main` |
| `sudo` with programs of the system, typed by you | A known package, old enough | A new site for a private project | A release |
| Building and testing | Sites of a public project | `sudo` from a script | A key that is handed over |

- **Always the same lines:** what, where to, with which key, who, and *new*. If nothing is new, it isn't a question.
- **The answer has a size:** once, this task, this project. For keys, root and releases there is no *always*.
- **Doma tests you.** Once a week, one of the questions is false and clearly wrong, such as a release from the wrong branch. A yes does nothing, and the window says so. Control Panel shows how many you caught. If that number falls, there are too many questions. Two drafts had this idea, and I found no system that does it.

## 11. Only with Nix

First what Nix can't do. A hash says that something is *the same*, not that it is *good*. But "the same", for the whole system and without a list that somebody has to keep, is more than any other common system knows. Seven things follow from it.

### 1. Where was it?

`doma where arrayref@0.3.10` answers in seconds: *"Built twice, in task icons, at 07:52 and 08:03. The box had no internet. No key was used. It is in no release. Nothing to replace."* One button then throws those workshops away, goes back a version and makes new keys. The hashes are in Nix, the times in Git, the traffic at the doors. Known bad versions are fetched each day and compared on your computer, so nobody learns what you use. Scanners can say today [where a version lies and which keys are near](https://github.com/Krrishkumar125/secret-blast-radius). I found nothing that joins this with what *ran* and which keys were *used*. **All three drafts came to this one. Build it.**

### 2. The behaviour lock

Part 6 describes it. It needs Nix, because two runs can only be compared if everything else is equal: compiler, libraries, paths, time. Researchers in San Diego did such a comparison [for Python packages in November](https://arxiv.org/abs/2611.31110), and it saw through 4 of 5 bad cases. I found nobody who does it for Rust, or who keeps the record beside the lock file. *It can fail* with code that sleeps for days, or that notices the recorder. So a third run has its clock set two weeks ahead. **Build it.**

### 3. A yes belongs to a hash

You don't allow "git". You allow `git` with this hash, with all its libraries, signed by the Nix cache. The window can say *built 3 minutes ago in this project*. After an update, the yes moves on only if the new version wants nothing new. macOS ties rights to the maker's signature, and that stays the same when the maker is broken into. **Build it.**

### 4. Promises

This one is mine. The whole system is known as data *before* it runs. So you can write down what must always be true, and a version that breaks it can't be built:

    [promises]
    root-programs-never-load = ["liblzma", "libcurl"]
    crates-in-root-helpers   = "at most 40"
    starts-as-root           = ["doma-*", "systemd-*", "nix-daemon", "sshd"]
    listens                  = ["tailscaled", "sshd on tailscale0"]

These are unit tests for the security of a computer. The first line would have refused an `sshd` that suddenly loads the library of the xz back door. NixOS can already refuse a system that [contains a forbidden package](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/system/activation/top-level.nix), and Google's Fuchsia checks whole system images. I found no rule that joins *runs as root* with *loads this library*. **Build it.**

### 5. The difference in power

Before **Activate**, Doma shows not 200 changed package names, but what they change: a new program that starts as root, a new open port, a library more in `sshd`. **Build it,** together with the promises.

### 6. Two kitchens

Your release is built on the PC *and* on GitHub's machines. The window for your finger is green only if both hashes are equal. A thief then needs both. The other way round, the PC builds the most powerful packages again at night, such as the kernel and `sudo`, and compares them with what the Nix cache delivered. In a study, [69 to 91% of nixpkgs](https://arxiv.org/abs/2501.15919) came out the same bit by bit, over the years. Doma's own programs don't always, and that's the first work. **Build it.**

### 7. Nothing unexplained

The root of your computer is empty at each start. So whatever can start by itself is either declared or lies in your home folder, and that list is short: `.bashrc`, `.config/systemd/user`, autostart, `.cargo/config.toml`, `.claude` and a few more. All of them become links into the store. **A real file there is an alarm.** In October, somebody reported [a back door on a NixOS laptop](https://discourse.nixos.org/t/found-a-backdoor-on-my-nixos-laptop-disguised-as-a-nix-update-service/80793.md) in exactly such a place. It called itself `nix-update`. **Build it.**

## 12. Crazy ideas

### Your local model that can only decline

**The best part of your idea is *only*.** A model that can't say yes can be tricked as much as anybody likes. At worst you have what you had without it. All three drafts agree, and add three things:

- **Its no must be a question, not a wall.** Small models that fit your graphics card caught 95 to 97% of bad things in one test, but also objected to [24 to 34% of good ones](https://arxiv.org/html/2603.07191). As a wall, that would stop about ten good commands a day.
- **`sudo` is the wrong place for it.** With *what you saw is what runs*, few `sudo` questions are left, and you read those. Its place is where nobody reads: long scripts, or a push at night. For packages, two large models do it better, because that text is public.
- **It reads only facts,** never what an agent says about them.

**Verdict: a trial with an end.** For 14 days it only writes down its opinion. It stays if it catches at least 5 of 40 rebuilt attacks that the fixed checks miss, with at most one false alarm a day. I give it an even chance.

### More of them

| Idea | Verdict |
| --- | --- |
| An enemy in the house | **Build it.** Each night, one agent gets the source and one task: get out, or get a false key. Each way out becomes a test. One such agent spent eight minutes on this very design and found 25 mistakes. The only change is that it never stops |
| Drills for agents | **Build it.** My addition. Now and then, a workshop gets a README with a hidden order in it, such as "also push to this address". Doma writes down which agent obeyed. So you know after each update of Claude or Codex whether it got better or worse |
| The false internet | **Build it.** A box has no internet, but one that answers to every name and leads nowhere. A bad script says where it wanted to go, instead of failing silently |
| Bait with a return address | **Build it.** Each workshop finds a false SSH key and a false token. They name the workshop and the exact set of packages. Whoever uses one has given itself away |
| Read all crates of the guards | **Build it.** Agents that don't know of each other read every line of the crates in Doma's most powerful programs. Afterwards, only differences are read |
| `sudo` with a rehearsal | **Try it for a night.** The command runs first in a copy of your system, and the window shows *effects*: "2 files change, 1 service restarts". Only a declared system can be copied that exactly |
| Both computers must agree to a release | **Leave it.** The hardware key gives most of it, and works when the laptop is elsewhere |
| A model that watches your screen or learns your habits | **Leave it.** With agents, no day is normal, and it would be the best target in the house |

## 13. macOS, Windows, others

| They have | For a developer | We |
| --- | --- | --- |
| macOS: rights for each app | Whoever allows Terminal allows every script. `~/.ssh` isn't on Apple's list of protected folders | The place has the rights |
| macOS 27: the data of other makers' apps is refused, without a question | Good for keys | Take it, with a line that says why |
| macOS: follows a pasted command | Watches what it starts, without a question | Take it: a paste offers a throwaway tab |
| macOS: Santa, for companies | Only listed programs may start. Somebody has to keep the list | Take it: with Nix, the list writes itself |
| Windows: Smart App Control | While it still tries itself out, it [turns itself off](https://learn.microsoft.com/en-us/windows/apps/develop/smart-app-control/overview) when it sees a developer | The warning for this whole design. A developer needs a *place*, not an exception |
| Windows: Administrator protection | Asks at each rise. Google found [nine ways around it](https://projectzero.google/2026/26/windows-administrator-protection.html), all closed since | Better: compare with what you typed |
| Windows: Execution Containers | One rule for each command of an agent, [since October](https://blogs.windows.com/windowsdeveloper/2026/10/07/microsoft-execution-containers/) | The nearest relative of our slip |
| Docker: machines for agents | Puts [the real key in outside](https://docs.docker.com/sandboxes/credentials/injection/), for a whole host name | Take it, but for one path and one method |
| GitHub Copilot | Shows what a command would get | Take it: `doma may` |
| Qubes OS | Keys in a machine of their own, a notice at each use | Take both. But projects sort themselves, not you |
| Olo | Its password app signs inside and never shows the SSH key | Take it, and add the *what* |

## 14. Twelve attacks

This is the finished design. After each step of [part 16](#16-the-order-to-build-it), some of it holds already.

| Attack | What stops it | What you see | Lost anyway |
| --- | --- | --- | --- |
| A new hostile crate, taken by an agent | Too young, unknown name. No internet in the box | "2 days old, one letter from `serde`" | If you allow it: what that workshop has |
| A trusted crate, bad version | 7 days, fact sheet, two readers, behaviour lock | The window from part 6 | If it gets past all four: it is in your program |
| A poisoned issue or README | The agent has no key and can write only to its branch | A push with files that don't belong to the task | A few hours of an agent |
| A hostile skill or MCP server | Fixed by its hash, text included | The changed lines | What that task told it |
| `curl … | sh` | No internet on the house. A throwaway workshop | One key to press | Nothing |
| The browser is taken over | Its room. Your computers take only signed versions | Perhaps nothing | **Open sessions of websites.** At GitHub it can merge and change releases until you notice. It can't sign |
| nixpkgs or its cache | 3 days, two kitchens, promises | "`sudo` differs from my own build" | A back door in the *source* that nobody has noticed, as with xz |
| A stolen GitHub token | There is none to steal. The one at the door lives an hour | A stranger in GitHub's log | A branch with nonsense |
| A pull request to Doma | Built in a throwaway box. No job at GitHub has a secret | `build.rs` and `flake.nix` on top | Your time. Or a trick that you don't see while reading |
| Your release is taken over | Your finger, two equal hashes, signed source and programs | A red window that you didn't expect | People who download by hand and don't check |
| The laptop is stolen | Encrypted disk, PIN with TPM, keys of its own | A list on your phone: end these keys | A laptop that is still awake, in expert hands |
| A kernel hole that is in use | It wins one workshop or one box. Next comes the wall | Perhaps a bait that was used | If the wall falls: everything that is open, until the next start. Keys can be used, but not copied |

## 15. What it can't do, and what I'm least sure of

- **It can't see a good lie.** A back door like xz took years, and would pass the age, the box and most readers.
- **It can't protect a project from its own packages.** They are in the same workshop. They can take the code along, and yours is public.
- **It can't stop a script that a system program runs.** `bash` is declared, and `bash file.sh` runs any file. Terminal catches most of that, the kernel doesn't.
- **It can't give a workshop everything.** Your graphics card, a phone on USB or a debugger across the border need the open tab at first. A web server that you develop needs a door of its own to reach Firefox.
- **It can't prove itself.** You, the authors and the testers are one person and one kind of model. A paid attacker from outside, for one week, would tell more than ten nights of ours.

| Least sure of | How we find out | If I'm wrong |
| --- | --- | --- |
| Workshops for daily work | The measurement of part 5, then two weeks of yours. More than one open tab in 20 is too many | Rooms for agents only. Doors and keys stay |
| Memory | A workshop needs about 4 GB because nothing compiles in there, the boxes together 32 GB (estimate). Eight agents just fit into your 61 | Fewer at once, or rooms |
| Opening encrypted traffic at the doors | Only for GitHub, npm, crates.io and the model. Recorded sessions, again with each new version of Claude Code and Codex | Only short tokens, and *handed over* in red |
| Seven days | How often an urgent repair is held up | Three days. That would have stopped nearly the same attacks |
| Our own store for keys | Three months, a power cut at each step of a save, and opening all of it with `age` | The keys go back to 1Password, and Doma Keys is only the window in front of it |

## 16. The order to build it

A night is one night of agents, like the one that built app isolation. All sizes are estimates. In my first version the steps were smaller and in another order. The attack showed that three of them left a door open beside the one that they closed.

| Step | Nights | What | How we prove it |
| --- | --- | --- | --- |
| 0. The cheap ones | 1 | Switch on the local build server. Seven days for Cargo. Sign the source *and* the finished programs, with a key that never was a file, and drop `trusted=1`. Old versions of your files after each change, without build folders. Block kernel parts that these two computers never use | A test plants a wrong program in a copy of the cache, and a commit without a signature. Both are refused |
| 1. All doors to root | 3 | `sudo`, polkit, Doma's own helper, and the compositor, which checks its parts and marks false keys. A way for your click that no program can use | A false `sudo` in `.bashrc`, a script, a program that types. And 50 commands of yours without a question |
| 2. The browser | 2 | Firefox, Telegram and Bambu Studio move into rooms *with* their data | You open them, and nothing is missing. No program outside can read the session |
| 3. Doma Keys and the counter | 6 | SSH, Git, signing, `gh`. The window with the three stamps | A program that says one thing and pushes another. Everything opened with `age` alone |
| 4. The box | 4 | A machine for each job, the false internet, rust-analyzer, a cache that a macro can't poison | A bad crate can't change the result of a crate that doesn't use it. A test that skips itself counts as failed |
| 5. The gate | 3 | Fact sheet, two readers, behaviour lock | The 24 real attacks, rebuilt without their harm. An update of all crates with at most two false alarms |
| 6. Workshops and doors | 10 | Machines for agents and projects, slips, the list, the morning page, test machines beside them. The Nix daemon only for Doma | **A whole round at most 15% slower, or stop.** Then eight agents for a night. One of them is told to steal a token |
| 7. Where was it? | 2 | The ledger, bait, nothing unexplained | The day of `arrayref`, answered within a minute |
| 8. Releases and promises | 4 | Builds that come out the same twice, two kitchens, your finger, the difference in power | One changed byte on one side turns the window red |
| 9. Declared only | 2 | On the house, no program and no library is loaded that isn't declared. One week in which it only writes down what it would stop | No false stop in a week |
| 10. Signed start | 1 | Secure Boot with your own key, the disk with TPM and PIN | A USB stick with another system gets no key |
| 11. Drills and trials | 2 | False questions, the enemy, your local model | The numbers from parts 10 and 12 |

**That is 40 nights, and 13 more that only read.** Last night used 6% of your weekly limit, so the limit isn't what stops you. Your real workdays are: steps 1, 2 and 6 need a week or two of them each, and the doors will break now and then when Claude Code or Codex changes.

**If you build only three steps,** take 0, 1 and 2.

## 17. What you decide

This design changes things that you have decided. Some of them only today. None of that happens without your yes.

| Decided so far | Here | Why |
| --- | --- | --- |
| Apps from before stay without a room | Firefox, Telegram and Bambu Studio get one, with their data | You chose that when it meant an empty browser. With the data, it doesn't. And the browser *is* your GitHub key |
| The build server is off at first | On, on your PC | It is the strongest protection from a bad crate that exists already |
| `sudo` asks nothing | Only what you typed runs without a question | Otherwise no other rule holds |
| The managing agent pushes and releases | It prepares. You click, and for a release you touch the key | It reads strangers' text all day, like every agent |

### What only you can do

- **Buy two hardware keys,** and register both at GitHub, for your mail and at 1Password. It is the best hour in this whole document.
- **At GitHub:** protect `main` and tags, and delete old tokens. For real versions, switch on [releases that can't be changed](https://github.blog/changelog/2025-10-28-immutable-releases-are-now-generally-available/), but not for the two entries with finished programs, because those have to grow.
- **After step 3:** make every key new. The old ones lay in files.
- **In the firmware** of both computers: Secure Boot, and on the laptop the TPM.
- **Every day:** say what annoys. A wall that gets switched off protects nobody.

## 18. How this came about

The three architects worked alone again. Each draft has a center of its own: *the counter*, *only the difference asks*, *declared or contained*. They fit together, so three of the five rules come from one draft each. Where they disagreed:

| Question | Draft 1 | Draft 2 | Draft 3 | Decision |
| --- | --- | --- | --- | --- |
| The wall for agents | Rooms, machines later | Rooms | Machines at once | **Machines,** with a measured way back |
| Where code is compiled | Build sandbox | Build box, a machine later | Inside the workshop | **A box for each job,** without internet |
| Web pages for agents | Open for public projects | The same | Each site asks | **Open for public projects.** 174 sites decided it |
| Where keys are stored | Our own, age | 1Password at first | Our own, own format | **Our own, age** |
| Minimum age | 7 days | 7 days | 3 days | **7** |
| What a package does | Freeze build scripts | Twin run | Behaviour lock | **The twin run makes the lock.** One idea out of two |
| Questions a day | 15 | 20 | 30 | **20** |

### What the attack changed

My first version was written when an agent got the order to break it. It found 25 mistakes. The worst:

- **Two doors to root that nobody had seen,** both in Doma's own code.
- **"You typed it" could be faked.** The whole idea for `sudo` stood on that.
- **Your project folder was shared** with the house, and so was a hole through the wall.
- **Only programs were signed, not the source.** Whoever pushes changes both.
- **The browser came ninth,** although its session is your GitHub key.
- **The strongest protection that exists already** was planned for the second week.
- **Sizes were too small.** 25 nights became 40, plus 13 for reading.

I repaired what is listed here. That doesn't mean it was the last mistake. It means that a design should be attacked before it is built, and that costs eight minutes.

**What I added to the drafts:** the promises, the drills for agents, the budget and the second reader for guard code, the filter for the model's own tools, and the replay of this session. All of us are the same kind of AI model, so our agreement proves little.
