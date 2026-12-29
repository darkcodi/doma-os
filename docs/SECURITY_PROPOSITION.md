# Security proposition

A desktop system for regular people that is very hard to break, hardly ever asks, and still runs Linux software.

**This is a proposition and no plan.** Nothing in it is decided, built or tested, and [Security](SECURITY.md) says what Doma really does. The owner asked for it on 29 December 2026: imagine a large company that builds a whole system by itself, except for the hardware and the Linux kernel, and design its security. Three AI agents each wrote a draft without knowing of the others, and a fourth wrote this from them. The company is imagined, the attacks and sources are real. [Part 15](#15-what-it-means-for-doma) says what it means for Doma.

A number marked *estimate* is a guess by the authors. The sign ° marks a source that was only seen in a search summary.

## 1. In one page

Today a computer trusts every program, and asks you when it isn't sure. But programs get taken over, and people in a hurry say yes. This system does the opposite. **It trusts no program, and it hardly ever asks.**

1. **Every program lives in a room of its own.** A room is a small virtual machine: a computer inside the computer, with its own Linux. What goes wrong in there stays in there.
2. **Handing over is the permission.** A room starts empty. A file gets in because you open it, drop it or paste it. So nobody has to ask.
3. **Never all three.** A room can hold **things from strangers**, hold **things of yours**, and have **a way out** to the internet. It never has all three. Before the third comes in, the system opens another room or closes the way out.
4. **Keys are used, never handed out.** Passwords and keys live in a vault. It signs in for a program. The program never sees the key.
5. **Undo at once, or wait a day.** What can be undone just happens. The few things that can't be undone wait 24 hours.

- **The measure:** No question on a normal day. Four choices on the first day.
- **The price:** 1 to 2 GB more memory, some battery, some online games, and about 300 people for four years (estimates).
- **The limit:** Nobody can stop a person who believes a liar and sends the money by hand.

If there is money for one year only, build the first two steps of [part 13](#13-the-order-to-build-it). They need no virtual machine, and they cover the harm that hits regular people most.

## 2. What really hurts people

| Harm, largest first | How large | Answer |
| --- | --- | --- |
| Being talked into it | False investments $8.65 billion, false support $2.13 billion. People of 60 and older lost $7.7 billion ([reported to the FBI for 2025](https://cyberscoop.com/fbi-internet-crime-complaint-center-annual-cybercrime-report/)) | Rule 5, but weakly |
| Stolen accounts | Phishing, and programs that copy the sessions of the browser. Google: "no reliable way to prevent" that copying "using software alone on any operating system" ([April 2026](https://blog.google/security/protecting-cookies-with-device-bound-session-credentials/)) | Rules 1 and 4 |
| Everything is gone | Broken disk, lost laptop, forgotten password. We found no number that we trust | Rule 5 |
| Good software turns bad | 24 attacks on developers since 2024 in our own list, most of them over within hours | Rules 1, 3, 4 |
| The laptop is stolen | No good number | PIN and security chip |
| Somebody close | A partner, a child, a guest. No good number | A key for each person |
| Ransomware at home | $32 million at the FBI, which calls its own figure "artificially low" | Rules 1 and 5 |
| Unknown holes | [90 were in use in 2025](https://cloud.google.com/blog/topics/threat-intelligence/2025-zero-day-review/), mostly against companies and chosen people | Rule 1 |

**The largest harm needs no hole at all.** In Singapore, 81.8% of the scams reported in 2025 were transfers that the victims [made themselves](https://www.police.gov.sg/-/media/SPF/Advisories/Scams/Annual-Scam-and-Cybercrime-Brief-2025.pdf). A perfect wall changes nothing there. That's why time, other people and undo are part of the architecture.

**Asking isn't a protection.** Users of the AI tool Claude Code say yes to 97% of its questions. In a test by its maker, paid testers noticed 13.6% of the dangerous commands, and about 5% after 50 questions ([August 2026](https://claude.com/blog/auto-mode-default-in-claude-code)). In a laboratory, a bank's security picture was replaced by a false notice. [23 of 25 people](https://www.cl.cam.ac.uk/~jo262/papers/emperor.pdf) typed their real password anyway.

### When two goals collide

| Conflict | Who wins |
| --- | --- |
| Getting data back, or keeping it secret | **Getting it back,** but never by the company alone |
| Few questions, or fine control | **Few questions** |
| Old software, or the wall | **The wall.** Old software gets a world of its own |
| Speed, or the wall, in games | **Speed.** So the room of a game holds nothing else of value |
| The owner's freedom, or protection | **Freedom, one day later.** Everything can be switched off, but not during a phone call |

Out of scope: a laboratory with the opened device, changed hardware or firmware, violence, and a maker who turns against its own users. The last one we can only make visible.

## 3. The house

![Five rooms with their own Linux above a wall. Below it Net, Engine, Files and Vault, and under those the Floor, a small hypervisor](images/security-proposition/house.svg)

*Everything foreign is above the wall. The squares show what a room holds: orange for strangers, blue for yours, green for a way out. No room has all three.*

The system obeys its own rule. The part that talks sees no documents. The part that has the documents can't talk. The main Linux runs only programs that we have signed. It has no command line, no administrator, and **it never opens anything that a stranger made**: no picture, no font, no archive, no USB stick. A preview of a photo is made in a room and arrives as plain pixels.

| Part | What happens when an attacker takes it over |
| --- | --- |
| A room | Only what this room was given is lost. Its Linux is fresh again at the next start |
| Net | The attacker can disturb, and sees which servers you visit. The traffic is encrypted |
| Files | All documents can be read. To send them out takes a second hole |
| Engine | **Bad.** The attacker sees your screen and can act as you until the next start. Keys can be used, but not copied, and nothing stays |
| Vault | **Worst.** All keys. So it has no internet, reads no foreign format, and knows about 20 kinds of messages |
| Floor | All walls are down until the next start |

**The drafts are too kind to themselves here.** A fallen Engine can ask Files for a document as if you had clicked. And whoever broke out of a room still has that room as a way out. So Files hands out one document at a time, keeps a list, and stops at a flood. Splitting the system makes theft slower and visible. It doesn't make it impossible.

### Start and updates

- **Only our signed system starts,** with our own key. In July 2026, [11 old start programs](https://www.eset.com/blog/en/research/forgotten-uefi-shims-undermining-secure-boot/) that Microsoft had signed for others turned out to get around Secure Boot.
- **The disk opens with a PIN and the security chip,** which allows few tries. The repair system never opens it. In May, a USB stick opened Windows disks [through exactly that side door](https://www.itnews.com.au/news/usb-stick-opens-windows-bitlocker-drives-in-new-zero-day-625859), where the chip alone guarded them.
- **Two copies of the system.** An update goes into the other one. If it doesn't start well, the computer goes back by itself.
- **In steps:** 1% of the computers, then 10%, then all within two days. For a hole in use, half a day.
- **Nobody gets a secret version.** Two places build each version and compare. Two of three keys sign it. Each version is in a public list, and a computer refuses what isn't in there.

## 4. The wall

Containers and Flatpak share the main Linux with everything else. So the wall is that whole kernel, with all its holes. In 2026, one of them, Copy Fail, [was used in real attacks](https://thehackernews.com/2026/05/cisa-adds-actively-exploited-linux-root.html). It worked [unchanged on the four large distributions](https://copy.fail/) that its finders tried, and they showed [a way out of a container](https://xint.io/blog/copy-fail-pod-to-host) with it.

With a room of its own, an attacker may own the inner Linux and has won nothing yet. What is left to attack is KVM, the part of Linux that runs virtual machines. **That wall is better, but not perfect.** Four ways through it became known in 2026:

| Escape | What it needed | Here |
| --- | --- | --- |
| [Januscape](https://thehackernews.com/2026/07/16-year-old-linux-kvm-flaw-lets-guest.html) | Virtual machines inside virtual machines | Switched off |
| [Zapscape](https://github.com/V4bel/Zapscape) | The same | Switched off |
| [ITScape](https://github.com/V4bel/ITScape/blob/main/assets/write-up.md), ARM only | An optional interrupt device (ITS) | Left out on purpose. Some tools add it by themselves |
| [PwnEscape](https://www.csoonline.com/article/4237999/kvm-escape-exposes-broader-attack-surface-in-linux-networking.html) | A main Linux that takes apart its guests' packets | Only Net does that, so only Net would have fallen |

By the published descriptions, none of them would have opened the main system here. Nobody has tested that, and there will be a fifth. That's what the Floor is for.

### Decision: a room is a contract, not a machine

All three drafts define a room as a virtual machine. I define it by its eight doors: picture, input, sound, files, packets, clipboard, notices, graphics commands. What stands behind the doors may change.

At first, well-known apps are kept apart by Linux itself, and only strangers get a virtual machine. Later everybody does. So people have something after two years instead of three, apps move one at a time, and cheap computers keep a way out: quiet apps that never read anything from strangers may share one machine.

### How Linux software runs in there

Unchanged. Inside is an ordinary Linux with a home folder, `sudo`, X11 and containers. A `.deb`, an AppImage, a Flatpak or a script from a website is just the first program in a new room. An old program with a file window of its own finds an empty folder. For that, the window frame has a button, **Give a file**. I expect most complaints here.

Our own programs get no exception. Mail, pictures and PDF read things from strangers, so they live in rooms like everybody else.

### The weakest spot: the graphics chip

Its driver is huge and sits in the main Linux. So there are three levels. **No chip** for files from strangers and for banks. **Filtered commands** for ordinary apps. **Direct access** for games, whose room holds nothing else. If the main system falls one day, I expect it to happen here.

### Rejected

- **gVisor,** a Linux kernel rewritten as a program: needs less memory, but this month [four holes in a row](https://thehackernews.com/2026/12/researchers-chain-four-gvisor-flaws-to.html) led out of it, in its normal setup.
- **Qubes OS:** the right wall and the wrong unit. People have to sort their life into areas. Here the system sorts.
- **Fuchsia or seL4 as the base:** cleaner, but without drivers for the laptops that people buy.
- **A hypervisor of our own.** One draft wants it. I take pKVM, which Google uses in Android. Even there, Google closed [six critical holes](https://source.android.com/docs/security/bulletin/googlebook/2026/2026-12-01) in its version for laptops this month. A new one by us wouldn't have fewer.

## 5. Never all three

This is the center of the proposition. Meta recommends the idea [for AI agents](https://ai.meta.com/blog/practical-ai-agent-security/), and the drafts apply it to them. I apply it to everything. A word processor that opens a manipulated letter is in the same position as an agent that reads a manipulated web page.

- **Strangers:** The room has taken in something from somebody you don't know: a web page, a mail, a file, a package. A program counts, too, if nobody knows its maker.
- **Yours:** The room can reach more of yours than the one thing you just gave it.
- **Way out:** The room can send something to where a stranger could read it.

| Room | Strangers | Yours | Way out |
| --- | --- | --- | --- |
| Web page | yes | no | yes |
| Attachment, download, file from a USB stick | yes | no | no |
| Office program with your letters | no | yes | yes, to its maker's service |
| A developer's project | yes, packages | no, only this project | yes |
| AI agent in a project | yes | yes, for an agent the project counts | no, only its own model |
| Unknown program that you give a whole folder | yes | yes | no, switched off, with a switch in the window frame |
| Search, backup, previews of the system | no | yes | no, a backup leaves only encrypted |
| Messenger from another maker | yes | yes | yes, but only to its own service |

The last line is the honest exception. A messenger needs all three to be a messenger. If it is taken over, its messages are lost, and its page in the store says so. Our own mail program is split: the list of messages is in one room, and each message is drawn in another.

### The attack that all three drafts overlooked

Each draft opens an attachment in a throwaway room. None says what happens *tomorrow*, when the same file lies in your Documents.

![Without a mark, a saved attachment is opened a day later beside all letters and the internet. With a mark, it always opens in a room of its own](images/security-proposition/mark.svg)

*Above, one manipulated file meets years of letters and a way out. Below, it never does, however long it lies there.*

- **Files keeps the mark, not the file.** Windows writes such a mark beside the file, and it gets lost when an archive is unpacked or a disk image is opened. [Known attackers use that](https://attack.mitre.org/techniques/T1553/005/), for example with [7-Zip against Ukrainian authorities](https://www.trendaisecurity.com/en-us/resources-insights/trendai-security-blog/cve-2025-0411-ukrainian-organizations-targeted).
- **It goes by who writes.** Whatever comes out of a room that holds something from strangers is marked, too. Unpacking, copying or converting doesn't help. Files from USB sticks and network folders count as strange.
- **You hardly notice it.** You can edit, print and send such a file. It only opens in a room of its own, without a way out. In time, many files will have the mark. That's fine: it isn't a warning, and nobody has to remove it.

**What this rule can't do:** a file that you hand to a program that talks can leave. That's what handing over means.

## 6. Browser, keys, files

### The browser splits itself

- **Important sites have a room each:** the bank, the main mailbox, authorities, health, and the account that can reset all others. A signed list decides, not a question.
- **Other sites with a sign-in** share one room. **Everything else** runs in a room that is thrown away.
- **Sign-in cookies stay outside** of the part that draws pages. A page that takes over its room can act while it is open. It can't take the session along.
- **Extensions.** No draft has an answer for them, although a wave in early 2025 reached [2.6 million users](https://www.theregister.com/2025/01/22/supply_chain_attack_chrome_extension/)°. Rule 3 gives one: an extension that reads your pages has no way out. The system fetches the lists for ad blockers. In the rooms of important sites, no foreign extension runs.
- **Chrome and Firefox run unchanged,** each in one room. That protects the computer from them, but not one website from another.

### Keys

- **The Vault makes passwords and fills them in,** only at the right address. You don't know most of them, so nobody can talk them out of you.
- **Passkeys and SSH keys sign inside the Vault.** No program ever has the key itself.
- **Programs such as `gh` or npm get a placeholder.** The real token is put in outside, and only for this project and its own server. That matters: at least 8 of the 24 attacks carried their loot out through GitHub itself.

### Files

- **Every save keeps the version before it** for 30 days, and one a month for a year, against damage that comes slowly. No program can delete versions.
- **If the disk is full, the room that fills it is stopped.** Old versions never make way, or an attacker would simply fill the disk.
- **An encrypted backup runs from the first day.** Deleting there takes 30 days, also for you, and so for anybody who controls your computer.

### Lost, stolen, forgotten

**Any two of five keepers bring everything back:** this computer, your phone, a person you trust, a printed sheet, and our safe. The safe opens only after we have checked who you are, and after three days with a notice on all your devices. Alone it opens nothing, not for us and not for a court.

One draft lets the PIN alone open the backup from anywhere, and says elsewhere that a stolen PIN is worthless. Both can't be true. So it always takes two. *The price:* two dishonest keepers get in, and whoever loses four of five has lost the data.

**A stolen laptop** asks for the PIN at each start. After two hours of sleep, the memory goes to the encrypted disk, and no key is left in it. A fingerprint unlocks the screen, but never the disk.

## 7. People

|  | Questions | Touches |
| --- | --- | --- |
| First day | 4: a PIN, who may help you back in, where the backup goes, whether to bring your old things | 1 |
| Normal day | **0**, and at most one a week | up to 3 |
| A developer's day | 0 or 1 | up to 5 |

A question makes you decide. A touch confirms what you have just started, such as signing in. Only one draft counts touches. I count them, because they cost attention, too.

### The seven questions that exist

| When | What it says |
| --- | --- |
| See and hear | "Zoom wants to see and hear you. While it is open / No" |
| Which one | "Which window should Maria see?" |
| New keyboard | "A new keyboard was plugged in. Type 4 7 1 9 on it." |
| It leaves for good | "Your assistant wants to send this mail to 3 people." With the text. "Send / No" |
| Wrong place | "This is your password for My Bank. This page is mybank-help.com. Open My Bank / It is the same company" |
| Help from outside | "Peter can see this window and point at things, but not click." |
| From tomorrow | "This starts tomorrow at 15:40. If somebody on the phone asked you to do this, it's a scam." |

These never exist: *Do you trust this program? Enter your password to continue. May it use this address?* Nobody can answer them.

### When a question may come

Only right after you did something in that program, and at most once a day for each program. Two drafts also want a hard limit for the whole computer: after two questions, the system says no by itself. **I reject that, because it can be turned against you.** Two junk programs use it up in the morning, and in the afternoon your video call gets a silent no. The number for each day is a test that we have to pass before we ship.

### A fake question is worth nothing

People can't tell a fake window from a real one, so we don't count on it. **A yes is a fingerprint, or one second on the system key.** It goes to the system first, and no program ever receives it. If nothing is waiting, the system says so. The PIN belongs only on the lock screen. The system draws the frame and the name of each window, and the system key always leads out of a full screen.

### The voice on the phone

- **A stranger may point, but never click.** Clicking is for people on your list, and a new name on it counts from tomorrow.
- **While somebody watches,** the bank, the Vault and all questions are black for them.
- **Five things wait a day:** letting a new person click, taking passwords out, changing keepers, switching off versions, backup or a wall, and giving a program all files or control over other windows. One of your keepers can shorten the wait from their own device. So your daughter can help today, and the caller can't. Changing the clock doesn't help.
- **Tell the bank.** This is my addition, and it needs the banks. If somebody helped from outside today, or a new helper is waiting, the system can tell your bank one thing: *this person may be under pressure.* You see that it does. The bank can then hold the transfer. When people make the transfer themselves, it is the only place where it can still be stopped.

**The evidence is thin.** Android has such a day of waiting since August 2026. Its head [thinks](https://thehackernews.com/2026/03/google-adds-24-hour-wait-for-unverified.html) that it becomes "much harder for attackers to persist". Nobody has published a number yet.

### Everybody else at this computer

Each person has a PIN, keys and files of their own, and nobody can read another's, not even whoever bought the computer. A child's wish goes to the parent's device. Screen readers and other help for people with disabilities are part of the system from step 1. Otherwise the rule that no program controls other windows would lock out exactly those who need it.

## 8. Terminal, developers, AI agents

They get no second, weaker system. What developers need is freedom *inside*, and a room has all of it.

| What runs | What it sees | Way out |
| --- | --- | --- |
| Our own tools: `ls`, `cp`, `grep`, the editor | All your files | none |
| Everything foreign: `npm`, `python`, `cargo`, a script | The project folder and its tools | yes |
| `sudo`, `docker`, `apt` in a project | The whole system of *this room* | yes |

- **The folder is the room.** Whoever goes into a project is in its room, and a line above the prompt says so. A pasted command outside of a project gets a room that is thrown away.
- **A gate for packages.** npm, PyPI, crates.io and editor extensions deliver nothing younger than three days, unless it repairs a known hole. The system enforces it, not the project. One project had set seven days, and [its tool silently ignored it](https://nx.dev/blog/nx-console-v18-95-0-postmortem).
- **What it brings:** only its folder and a minimum age of seven days would together have stopped 21 of the 24 attacks. That is our own assessment. With three days, it should be nearly the same, because most bad packages were gone within hours.
- **What is left:** a bad package can still take *this* project along.

### AI agents

Assume that an agent will be tricked. Researchers got through [12 of 12 published defences](https://arxiv.org/abs/2510.09023), most of them in over 90% of tries. So the limit is around the agent and not in it.

- **It works on a copy** of the project. Everything can be undone, so inside it never asks.
- **It reads the web through a second room** that has nothing of yours.
- **Sending, paying and publishing become drafts.** The system shows what is really sent, and one touch sends it.

*The price:* one editor for each project, and no virtual machines inside a room. An Android emulator runs beside it instead. An agent that reads all your mail *and* roams the web doesn't exist here in one piece.

## 9. Installing, noticing, repairing

- **Installing means making a room.** It gives nothing away, so nobody asks and nobody warns. The store says who made something. It isn't the wall.
- **An update never gets more than the version before.** If the maker has been sold, it waits a week, and a person looks at it.
- **We watch the edges of rooms, not your files:** false keys as bait in each room, many files that change fast, a program that isn't signed.
- **You hear what happened, not what might.** "A package in Shop searched for keys. It was stopped and got nothing."
- **Undo** works for one file, for one app with its data, or for the whole computer.
- **Two facts leave the computer:** that a wall was broken, and that an update failed. No names, no content, through a third party that hides the address, and with one switch. One draft sends nothing at all. I decided against that: without these two facts, we would learn about a bad update from the newspaper.

## 10. Ten attacks

| Attack | What stops it | What is left | Questions |
| --- | --- | --- | --- |
| A poisoned npm package | It is too young. If not: its room has one project, placeholders instead of keys, and bait | The project itself can be copied | 0 |
| A manipulated invoice | Its own room without a way out, today and in a year | A hole in the wall | 0 |
| A website takes over the browser | The room is thrown away. Bank, mailbox and files are elsewhere | What you typed on that page | 0 |
| "This is Microsoft support" | The caller can point, not click. The bank is black for them | If you make the transfer, only the bank can stop it | 1 |
| Ransomware in a cracked game | Its room is empty. Versions can't be deleted | Nothing, if it was given nothing | 0 |
| A laptop left on a train | PIN and security chip. After two hours, no key is in memory | An expert within those two hours | 0 |
| A good app gets a bad update | Steps, bait, no new rights, and a way back | What the app already had | 0 |
| An agent obeys a web page | The part that reads has nothing. The part that has something can't talk | An odd draft that you send anyway | 1 |
| A USB stick that types | It is mute until somebody types four digits on it. Its drivers run in a room | Laptops where keyboard and USB share one controller | 1 |
| A kernel hole that everybody uses | The attacker is master of one room | A hole in KVM or the graphics driver: your screen until the next start, but not your keys | 0 |

Three questions in ten attacks, and each is about something that you can see.

## 11. What it costs

| What | Cost |
| --- | --- |
| Memory for each room | 60 to 120 MB is the goal. [One test](https://computingforgeeks.com/gvisor-vs-kata-containers-vs-runc/) found 180 MB with today's tools, 31 for gVisor and 5 for a container |
| A normal day | 1 to 2 GB more (estimate). 8 GB is tight, 16 is good |
| Opening an app | 0.3 to 0.5 seconds longer, with an empty room kept ready (estimate) |
| Battery | 3 to 10% less (estimate, never measured). Rooms that you don't see stand still |
| Games | Up to 10% slower (estimate) |
| Disk | About a tenth for old versions (estimate) |
| People | The drafts say 180, 250 to 350, and 300, for four to five years (estimates) |

**What breaks:** online games whose protection against cheating refuses virtual machines, programs that bring kernel drivers, tools that control or watch other programs, virtual machines inside programs, and pairs that talk behind the scenes, such as a browser extension and its app. The most used pairs get a door from us.

## 12. What it can't do, and what I'm least sure of

- **It can't stop somebody who is convinced.** It takes away the hurry, the remote control and the loneliness, but not the belief.
- **It can't protect what a program needs for its work.** A messenger that turns bad has your messages.
- **It can't keep rooms fully silent.** Programs on one processor can measure each other. [VMScape](https://docs.kernel.org/admin-guide/hw-vuln/vmscape.html) is a recent example.
- **It can't check firmware and chips** that others make.

| Least sure of | How we find out | If I'm wrong |
| --- | --- | --- |
| The graphics chip for ordinary apps | Hired attackers try the filter for three months before step 4 | Only games and video get the chip |
| A day of waiting | 500 households, six months, together with banks | An hour, or only for people who choose it |
| One machine for each app on 8 GB | Measure after step 3 | Quiet apps share a machine |
| The Floor on Intel and AMD | In the normal Linux kernel, pKVM is ["experimental"](https://docs.kernel.org/next/virt/kvm/arm/pkvm.html) and for ARM. Google sells laptops with Intel chips and pKVM, but doesn't say that both are the same | The Vault stays without that protection there, and we say which computers have it |

## 13. The order to build it

| Step | Until month | What | What people have then |
| --- | --- | --- | --- |
| 1. Nothing is lost | 9 | Signed start with a way back, PIN with security chip, old versions, backup, five keepers, screen reader | Loss, theft and most ransomware hurt far less |
| 2. Nobody is rushed | 15 | The Vault, the touch, helpers who only point, the day of waiting | An answer to scams and stolen accounts |
| 3. Strangers get a room | 24 | The contract for all programs. Virtual machines for attachments, downloads, projects and agents. The mark, and the package gate | Rule 3 holds |
| 4. Everybody gets a wall | 36 | Virtual machines for all apps, the split browser, the graphics filter. Net and USB leave the main Linux | One hole is no longer enough |
| 5. The floor | 48 | pKVM below the main Linux, ARM first. Files and Vault move behind it | Even a fallen main system can't copy the keys |

## 14. How the drafts differed

The three architects worked alone, with the same task. They agree on virtual machines, on handing over as the permission, on a vault, on undo and on the day of waiting. **I don't count that as proof:** all three are the same AI model, and so am I. Where a decision hung on a fact, an independent check opened the source again. Ten of 24 needed a correction or a condition, and they are corrected here.

| Question | Draft 1 | Draft 2 | Draft 3 | Decision |
| --- | --- | --- | --- | --- |
| Below Linux | pKVM | Much of it ourselves | Our own hypervisor | **pKVM** |
| Where documents are | Main system | Main system | A machine of their own | **Their own machine.** The best idea in draft 3 |
| Internet in the main Linux | Until the end | None | None | **None,** from step 4 |
| Getting back in | Two of five | Two of four | One of four | **Two of five** |
| Limit for questions | In code | A test each quarter | In code | **For each program in code,** for the day a test |
| Never all three | Agents | Agents | Agents, and a softer rule for the rest | **Every room** |
| Reports to the maker | None | Two kinds | Counts | **Two facts,** one switch |
| Websites | Important ones apart | Important ones apart | Also a throwaway room for the rest | **As in draft 3** |

**What I added:** the mark that stays, an answer for extensions, the room as a contract, a limit for questions that can't be turned against you, the signal to the bank, and one old version a month.

## 15. What it means for Doma

Doma isn't a company with 300 people, and it is made for one person. But it has more of this than I expected, and one hole that undoes much of it.

| Rule | Doma has | What is missing |
| --- | --- | --- |
| 1. Rooms | Apps from outside run in rooms. Pictures are read by a program without rights | All rooms share one Linux kernel. A virtual machine exists only for **Open in VM** |
| 2. Handing over | File dialog, Explorer and paste already work like that | Doma also asks for each file and each internet address that an app wants by itself |
| 3. Never all three | – | An app can be allowed your letters, a stranger's file and the internet, all at once |
| 4. Keys | Apps in rooms can't see `~/.ssh` | Everything in Terminal can |
| 5. Undo | System, settings and apps go back in History | Your documents don't. There are no old versions and no backup of large files |
| Start | The disk is encrypted | Secure Boot has to be off, so somebody with the laptop in hand could change what starts |
| `sudo` | – | **It asks nothing.** Any script in Terminal becomes root, and then no rule holds |

### What I would do, in this order

1. **`sudo` only for your own hands.** You type it, and it works as today. A script or an agent gets a window. It is small, and everything else depends on it.
2. **Old versions that no program can delete.** Doma's file system, Btrfs, makes copies cheap, and a history of files is already planned.
3. **Files from strangers open in a throwaway room without internet,** and Doma keeps the mark. The rooms exist.
4. **In Terminal, the folder is the room.** The system's own tools see everything and have no internet. Everything else sees its project. So `cp ~/Downloads/a.zip .` just works, because `cp` can't talk to anybody. How far a command in Terminal reaches is still an open question.
5. **Keys are used, not handed out.** SSH first.
6. **Rule 3 in place of the question for each address.**
7. **A signed start, with security chip and PIN.**
8. **A virtual machine as the wall** for rooms with strangers in them. Doma already has crosvm for that.

### Two decisions of the owner would change

On 28 December 2026 the owner decided that each internet address and each file is a question of its own. This proposition says the opposite for addresses: nobody can judge them, people say yes to nearly all, and an app that has nothing of yours has nothing to send.

And `sudo` would no longer be silent for scripts. It still wouldn't ask for a password.

I wouldn't build the safe, the Floor, the steps for updates or the signal to the bank for Doma. Those need a company.
