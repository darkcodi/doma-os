# Doma Keys

One place for everything secret: logins, passkeys, one-time codes, SSH keys, tokens, the `.env` values of projects, notes, and the passwords that apps save. The first half says what you get from it. [The second half](#inside) is for whoever changes it.

The owner [chose it](SECURITY_OPTIONS.md#f-doma-keys) on 30 December 2026, with its pictures. How it works inside was decided by the agent on the same day and is [proposed](DECISIONS.md#filled-in-by-these-docs).

## What you get

- **It opens when you sign in** and has no second password. When the screen locks, it closes.
- **In Firefox,** a click in a sign-in field shows your logins for this site. It fills in what you choose, and never anything by itself. After you sign in somewhere new, a balloon offers to save the login.
- **`git push`, `ssh` and `gh` use a key without seeing it.** When a program wants one, such as Claude Code, a window asks you: **Once**, or **Everything it starts, for 4 hours**. What you type yourself in Terminal needs no click, as with [root](SECURITY.md#becoming-root).
- **`cargo publish` and your own programs get the value itself,** after a click. `doma keys run -- cargo run` starts a command with the values of the project, so no `.env` has to lie around.
- **A log** says which program used which entry, when, and what you answered. **Allowed now** shows what is allowed until when, and takes it back.
- **Your PC and your laptop have the same entries.** They travel encrypted through the private repository of your profile.
- **24 words on paper bring everything back,** also if both computers are gone.
- **Everything gets in and out:** from 1Password, tables of browsers and other password managers, `.env` files and SSH keys, and out again as an encrypted file or a table.

**What isn't there:** an app for the phone, sharing with others, attached files, and other browsers than Firefox. 1Password doesn't export passkeys, so you make those anew on each site.

## Using it

**The window** has your entries at the left by kind, then the list, and the chosen entry below with **General**, **Who may use it**, **Used** and **Earlier values**. A password shows as dots until you click **Show**, and hides again after a minute.

**Copy** puts a value into the clipboard for one minute. It also goes when the screen locks or you close the window. Until then, the program whose window is in front can read it.

**To look at** has weak passwords, those that you use twice, tokens that end soon, and what a lost computer knew. It works them out here and asks nobody on the internet.

**Deleted** keeps an entry for 30 days. **Earlier values** keeps the last 10 of each field.

**Passwords of apps** are Chromium's, Signal's, Mail's and others. The apps look after them, so the window shows them only with **View › Passwords of apps**. An app gets back what it has saved itself. If another program wants it, a window asks.

### The 24 words

The first sign-in makes Doma Keys by itself, without a question. But until you have typed the 24 words, your entries are only on this computer, and **To look at** says so. **Tools › Computers…** takes the words of the paper that you have from your [recovery key](SECURITY.md#secrets), so there is one paper for everything.

- **A second computer** needs the words, or a yes on the first one, where both show the same 12 digits.
- **A lost computer:** **Remove** makes a new key. The lost one can read nothing that comes after that, and **To look at** lists the passwords to change. It can't make the lost computer forget what it has.
- **Both are lost:** a new computer needs the words and the address of your repository. For that, the setup offers a button that lets the words read the repository at GitHub. **Whoever finds the paper with the address on it has everything.** You can leave the address out and remember it.

If your repository can be read by everybody, nothing leaves the computer. Doma checks that each time before it sends. A server that only speaks SSH can't be asked, so there you tick *Only I can read this repository*.

### Git, `gh` and SSH

- **SSH keys** move in with a button in the window. Doma tries the key, then takes the private file away and leaves the `.pub`. Your `~/.ssh/config` works unchanged.
- **The window names the server** only if that has proven who it is. The branch and the number of commits are what Git says. A yes counts for this key and this server, and for no other.
- **Signing commits** is off. A box at each SSH key turns it on, and `git commit` then needs Doma Keys. A yes for pushing covers it.
- **Nobody there?** The question closes after 100 seconds, because GitHub hangs up soon after. A balloon says what was wanted. It has no **Allow**, because another program could fake that click.
- **`ssh -A`:** requests that come from another computer are always refused, and are in the log.
- **`gh`** asks once for reading and changing, because it has one token for both. Deleting a repository asks each time, and so does `cargo publish`.

### Turning it off

`security.doma-keys = false` in the profile removes the add-on, the SSH agent and the way for `gh`, after an activation. The entries stay on the disk, and so do the passwords of apps, because apps have no other place for them. `keys.firefox = false` turns off only the add-on. With `keys.close-with-screen = false`, it stays open while the screen is locked.

**Before you turn it off, export your SSH keys.** Their files are gone.

### If something is wrong

Signing in never waits for Doma Keys longer than 3 seconds and works without it. `doma keys status` says what is the matter. `doma keys unlock` opens it from a terminal, also over SSH. If the password was changed while it was closed, type the old one once, or the 24 words.

## Inside

Six parts share the work, and only one of them ever opens an entry.

## The parts

```mermaid
flowchart LR
    pam["PAM: sign-in, passwd"] -->|password| service
    subgraph keys["User doma-keys, no network"]
        service["doma-keys-service"]
    end
    guard["The guard, root"] <-->|"who is it? may it?"| service
    window["doma-keys, the window"] <--> service
    desk["doma-keys-desk"] <-->|"lists, session bus"| service
    firefox["Add-on, doma-keys-firefox"] <--> service
    ssh["ssh, git"] <-->|"SSH agent"| service
    gh["gh"] <--> github["doma-keys-github,<br/>a user of its own"] <-->|"token for one request"| service
    github <--> internet["GitHub"]
    profile["Profile service"] <-->|"sealed files"| service
    profile <--> repository["Your repository"]
```

| Program | Runs as | What it does |
| --- | --- | --- |
| `doma-keys-service` | `doma-keys` | Has the vault, and is the only one that opens an entry. No network, no rights, nothing swapped to a disk, no debugger |
| `doma-keys-sign-in` | root, started by PAM | Hands over the password and ends, after 3 seconds at the latest |
| `doma-keys-github` | `doma-keys-github` | Between `gh` and GitHub. The only part with a network. It gets the token for one request, after the question |
| `doma-keys-desk` | the owner, as a part of the session | Shows the list at a field, opens the window, and hands the service its connection to the session bus. It never gets a value |
| `doma-keys` | the owner, started by the session | The window |
| `doma-keys-firefox` | the owner, in Firefox's room | Carries messages from the add-on to the service. It decides nothing |
| `doma-key-look` | the owner, started by the guard | Reads what is about to be pushed or signed. The service can't read the owner's files, and root shouldn't |
| `git-credential-doma`, `cargo-credential-doma`, `doma keys` | the owner | Small helpers. They ask, and hand on the answer |

| Folder | What is there |
| --- | --- |
| `crates/keys` | **Read it first.** Entries, messages, who may ask for what (`rights.rs`), the words of each question (`uses.rs`), the client, and a made-up Doma Keys with the content of the pictures for every test and virtual screen |
| `crates/vault` | Entries with earlier values, sealing, merging two computers, import and export. No window, no service |
| `crates/key-programs` | The SSH agent, what Git is about to do, `gh`, `cargo`, `doma keys run` |
| `services/keys` | The service: sign-in, lock, doors, questions, passwords of apps. `trial/` has a small NixOS to try it in |
| `services/keys-firefox` | The add-on (`addon/`, the only JavaScript), the messenger, what fields are for, passkeys |
| `services/keys-github` | The part between `gh` and GitHub |
| `apps/keys`, `apps/keys-desk` | The window, and the part on the desktop |
| `nix/modules/doma-keys.nix` | Users, sockets, PAM, the policy for Firefox, settings of SSH, Git, Cargo and `gh` |

## Doors

systemd makes the sockets in `/run/doma-keys`, where only root can put anything. So no program can take the place of the service, and a password waits there while the service still starts.

| Socket | Who can connect | Language |
| --- | --- | --- |
| `sign-in` | root | One line, `signed-in <user>` or `changed <user>`, then the password (at most 512 bytes) until the sender closes its half. The answer is `taken` |
| `owner` | the owner | `crates/keys`: four bytes with the length, then JSON. Open files go along with the first byte |
| `ssh` | the owner | The protocol of the SSH agent. `SSH_AUTH_SOCK` leads there, unless it is set already |
| `gh` | the owner | HTTP from `gh`, which `doma-keys-github` answers |
| `github` | `doma-keys-github` | As `owner`, with one request: a token, with the process of `gh` as an open file |
| `firefox/socket` | the owner, and the room of Firefox | Messages of the add-on, as Firefox frames them |

**Rooms** get only the folder `firefox`, and only those whose app is a Firefox. The app can't choose its ID.

**Old and new meet here,** because an add-on, a window or a command can be older than the service. So requests, fields and events may be added, and never renamed or removed.

## Keys and files

```text
password ─ Argon2id ─► opens a slot ─► main key M (random, never changes)
                                        ├─ HKDF ─► P: this computer's own key, and its copy of the vault key V
                                        └─ HKDF ─► A: the passwords of apps
24 words ─► recovery key ─► V, in the repository
V ─► every entry
```

**Two keys, because a locked screen closes only one half.** Then the service forgets M, P, V and the entries, and keeps A. Mail goes on getting messages.

Everything is in `/var/lib/doma-keys`, which only this user can open. It is kept across restarts with the rest of the system's state. Each file is written beside the old one, synced, and put in its place.

| File | What it has |
| --- | --- |
| `slots.json` | `{"version": 1, "slots": […]}`: M for each password that opens it. Memory and rounds of Argon2, a salt of 16 bytes, M sealed with `doma-keys slot 1`, and the start of the computer in which it was made |
| `computer`, `vault-key` | The key of this computer from `crates/secrets`, and V with its generation. Both sealed with P |
| `set/` | The same files as in the repository |
| `apps/<32 digits>` | A password of an app, sealed with A |
| `here.sealed` | What stays on this computer: last uses, which key a server takes, sites that shouldn't be saved, hints that were ignored. Sealed with P. Uses while it is locked get in there afterwards |
| `check` | Nothing, sealed with M. It tells whether a key is the right one |

**Slots.** Argon2id takes 64 MiB, one lane, and as many rounds as last 400 ms on this computer, from 3 to 12. There are two slots while a password changes: if the power fails before the disk has the new account password, the old one signs in and has to open this, too. The next sign-in after a restart removes the one that wasn't used.

**A sealed file, version 1.** Entries, `mark`, `apps/…`, `computer`, `vault-key` and `here.sealed` all look like this:

| Bytes | |
| --- | --- |
| 12 | `DOMA KEYS 1` and a line break |
| 8 | The name of the key: the start of SHA-256 over `os.doma keys, name of a vault key, 1`, a line break, and the key |
| 24 | A random number |
| The rest | XChaCha20-Poly1305. Inside are four bytes with the length, highest first, the JSON, and zeros up to a multiple of 512 bytes (4096 for more than 4 KB) |

What is signed along is `os.doma keys, file, 1`, a line break, and the path of the file. So nobody can give one entry the name of another. A file that says `DOMA KEYS 2` is from a newer Doma: it stays as it is, and the window says so.

**An entry** is `{"kind", "made", "fields": {"password": [{"at": {"time", "by"}, "text"}, …]}, "deleted", "forgotten"}`, the newest value first. `crates/keys/src/entry.rs` has the names of all fields. A field that nobody knows counts as secret and is kept, because a newer Doma on the other computer may have made it.

**The set** has `entries/<digit>/<31 digits>`, `secrets/keys.toml` (the computers and the recovery key), `secrets/vault.age` (V for each of them, signed) and `mark`: who wrote it, when, a counter, and a checksum of what belongs to it.

## Sign-in, lock, sign-out

1. **PAM checks the password first.** Only then `pam_exec` starts `doma-keys-sign-in`, so a wrong password never gets here, and none is ever used to make a vault. The rule is `optional`. If the service hangs, the sign-in takes 3 seconds longer. The image without an account doesn't have the rule.
2. **The service says `taken` at once** and opens the slot afterwards. Whoever asks meanwhile waits.
3. **The desk hands over the session bus** as an open connection. So the service answers apps itself, and no program of the owner has the passwords of all apps in its memory.
4. **While it is open, systemd keeps M** in a sealed piece of memory (`FDSTORE`). If the service is replaced or crashes, it opens again without a password. After a lock, only A is kept there.
5. **The screen locks:** the property `Locked` of the session manager says so. SSH keys, tokens and projects that a permission of the guard still covers stay in memory until that permission ends, so agents can work on. Nothing else can be used, seen or asked for.
6. **Unlocking the screen:** `doma-check-password` has PAM check the password and then sends it as `Unlock`. The service checks it itself. After three wrong ones it takes longer each time, up to 32 seconds.
7. **Sign-out:** when the last session of the owner ends, everything is forgotten and taken off systemd's shelf.

**A new password** comes from `passwd`, also with `sudo`, and makes a new slot while Doma Keys is open. While it is closed, nobody can do that, and the state is `OtherPassword`.

**A closed vault never says that there is nothing.** An app that hears that makes a new key and writes it over the old one. It waits 20 seconds and then gets the error `IsLocked`.

**From oo7:** at the first sign-in after the update, the desk also hands over oo7's files. Nobody knows which app saved those entries. So the first program that asks for those of one app (`xdg:schema` and `application` in their attributes) gets them without a window and owns them from then on, and the log says so. **This is the one exception to the rule below.** If the same program wants those of a second app, a window asks. The files go after 30 days. **The update must not stop oo7 in the middle of a session,** so its unit and its line for `passwd` stay in the system for one more version.

## Who may ask for what

**A program of the owner never gets a value without a click.** The one exception is for [passwords from oo7](#sign-in-lock-sign-out). `crates/keys/src/rights.rs` decides it in one function. Every request is in there, so a new one doesn't compile without an answer.

| Who | How the service knows | Without a question | After a question |
| --- | --- | --- | --- |
| The window | Doma's own file, started by the session | Everything. A value only for **Show**, **Copy** or **Edit…**, one at a time, and each is in the log | |
| The desk | The same | Shows lists, says what was clicked. No values | |
| Search | The same | The names of all entries, no values | |
| Keys in your files | The same | Puts entries in, and asks whether one has the same value | |
| The profile service | The same | Sealed files | |
| `doma-keys-github` | Its own user | | A token for one request |
| `doma`, typed by the owner | The guard: only shells are between it and a terminal | Names of SSH keys, tokens and projects. Puts new entries in | Values |
| Every other program | | The same names | Values. Puts entries in |
| `ssh`, Git and `gh` | The guard: who has started them, and whether that was typed | What the owner has typed: signing in, pushing, signing, any request of `gh` | The same for everybody else |
| Apps, over the Secret Service | The guard: program, and group of the session | What they have saved themselves | What another one has saved |

- **"Doma's own file"** is what [the guard](SECURITY.md#becoming-root) finds out as root, with `Guard::who`: the same file on the disk as in an installed system, nothing loaded into it, and **the session manager** has started it. A start by systemd isn't enough, because every program can ask systemd for one, with a false desktop around it that clicks by itself.
- **The window checks the other half:** its connection to the desktop has to come from the session manager, too. It can't be debugged. And it takes **Show**, **Copy** and **Export** only from the real mouse and keyboard: over `desktop.sock`, every program of the owner can run a menu command of any window.
- **Values ask even if the owner typed the command,** because a program that was typed can [turn into another one](SECURITY.md#becoming-root) and read what comes out. For `git push` that would only use a key, and is in the log.
- **Logins and notes don't exist for programs.** The answer is the same as for a name that nobody has.
- **A private key never leaves,** except by **Export** or **Copy** in the window.
- **`Unlock`** is for everybody, because it needs the password.

## Questions and the log

The service asks through [the guard](SECURITY.md#becoming-root), which has a window that no program of the owner can reach. `crates/keys/src/uses.rs` has every sentence in it, and cleans every name that comes from a stranger.

- **A permission** is for one entry, one server and one program with everything it starts, except build scripts. It ends after 4 hours, with the program, or with **Take back**.
- **The process is held by the kernel** (`SO_PEERPIDFD`) from the moment it connects, so its number can't go to another one.
- **What is proven, and what is only said:** `ssh` hands over a signature of the server at the start (`session-bind@openssh.com`), and what it wants signed later belongs to that connection. For a commit, the service compares the text with the checksum. Branches, numbers and commands are only said.
- **The log is the guard's,** `Kind::Key`: `program` has the short words (*Push to github.com*), `what` the exact ones, `used` the entry, and `item` its number, with `@server` if there is one. `seen` says that the program got the value itself. `doma hit` reads that after a bad crate: what was seen has to be replaced.
- **The log and "used last" stay on this computer.** Otherwise each use would be a commit.

## Firefox

- **A policy installs the add-on** from `/etc/firefox/doma/keys.xpi`. It is about 250 lines, looks at a field only after a real click or Arrow Down, describes it, and fills it in. Rust decides what the field is for and which entries fit.
- **Only for this site:** Firefox says the address, and the page can't. An entry fits a host and what is below it, never across names that many share, such as `co.uk`, and only with `https` or on this computer itself. A frame gets what fits the frame.
- **The list is a window of Doma,** so no page can cover or change it. It opens only if the window with the keyboard belongs to the Firefox that asks. **The click in it is the consent.** Under remote control, Firefox gets nothing.
- **A new login** is offered in a balloon once its field has gone from the page. A program could fake that click, and would only save what was just typed. The earlier password stays.
- **Passkeys** are kept in the login, one field for each. The service makes and signs them (ES256). If none fits, Firefox asks for a security key as before.
- **Mozilla has to sign the add-on.** Until that is done, there is no policy, and the window says that the add-on isn't there yet. Firefox never goes back to an older add-on, so each one has to work with older and newer services.

## Both computers

**The set is under `refs/doma/keys`** in the repository of the profile, and not a branch: an older Doma would take a branch for the profile, and going back in [History](DESIGN.md#history) must not bring back old passwords.

1. **The profile service carries it,** and the service believes nothing that it brings. It gets the set (`Exchange`), hears what it should be instead, and sends that as one commit on top, never forced. If the other computer was faster, it starts again.
2. **When:** 30 seconds after a change, at least two minutes apart. It looks at the sign-in, after sleeping and unlocking, when the network comes back, when the window opens, and at the sign-out. Nothing repeats by itself, and a metered connection waits.
3. **Two changes become one** without a question. Another field each, and both count. The same field, and the newer value counts, with the other one first under **Earlier values**. A wrong clock can't undo a change, because each change is later than all before it in that entry.
4. **Private:** `send_sealed` in `crates/history` asks the server as a stranger before each send. If nobody can tell, nothing is sent.

The words also make an SSH key (HKDF with `os.doma recovery, SSH key for the Git host, 1`). GitHub gets its public half once as a deploy key that can only read. That is how a new computer reads the repository with nothing but the paper.

**Passwords of apps stay here.** They open data that is only on this computer.

## What an attacker gets

| Who | Gets | Doesn't get |
| --- | --- | --- |
| **A program that runs as you** | Names of SSH keys, tokens and projects. Can ask, and gets a pause after three no. Hears on the session bus what apps such as Chromium and `gh` fetch without encryption | Values, logins, and that they exist |
| **A program that you allowed** | The use of this key at this server until the permission ends. It can push something else than it said | The key itself, and other servers |
| **A program that got a value** | That value, for good | Anything else |
| **A website** | What you fill in there. A bad script on the right site reads that, too | Anything without your click, other sites, passkeys |
| **Somebody who has taken over Firefox** | What you fill in, and passkey sign-ins that you click | The rest |
| **`doma-keys-github`, taken over** | The token, once you allow a request | Everything else |
| **Your Git host, or whoever copies the repository** | How many entries there are, when each changes, about how large it is, and the names of your computers. A copy stays forever | Contents. It can't make, change or swap an entry. An older or incomplete set is noticed |
| **A stolen computer that is off** | Nothing with an encrypted disk. Otherwise it can try sign-in passwords, 64 MB and nearly half a second each | |
| **A computer that runs, with a locked screen** | From its memory: passwords of apps, and what a permission still covers | The rest |
| **Whoever finds the paper** | Everything, if the address is on it or they can read the repository | |
| **Root** | Everything while it is open. That is why [a program needs a click to become root](SECURITY.md#becoming-root) | Entries while it is closed |

`crates/keys`, `crates/vault` and `services/keys` have tests that try these. **A new way that somebody finds goes there.**

## What it doesn't protect from

- **What you allow.** The window says who asks and what for, and can't know what a program does with it.
- **Somebody who writes an attack for Doma itself.** The session and the compositor run as you. Whoever replaces the whole desktop can also show a false window.
- **What you see and paste.** A shared screen shows what you **Show**, and the window in front can read the clipboard for a minute.
- **An old set for a computer that has just come in.** It can't know better, so its window says before it goes on: *Last changed on 29 December by maple*.
- **Old copies in Git's history.** They are sealed with the same key. A password that has leaked has to be changed. Deleting it isn't enough.
- **Losing everything at once:** the computers and the paper. Nobody can help then.

## At rest

The service takes about 5 MB and never wakes up by itself. The only timers run after something has happened: 30 seconds after a change, at the end of a permission, and a minute after **Copy**. While a password is tried, it takes 64 MB more for half a second.

## Building and testing

- **Windows and programs** are built against the made-up Doma Keys (`doma_keys::fake`): in a test in memory, or over sockets in the folder that `DOMA_KEYS` names. It asks no guard and writes nothing to the disk.
- **Everything of `age`** needs `cargo --doma-backend=llvm`, because Cranelift can't compile it yet.
- **The sign-in** is tried with the real PAM, greetd and `passwd` in `services/keys/trial/machine.nix`, without root on your computer.
- **Secrets in memory** are `doma_keys::Secret`: they never print themselves, travel as Base64 so that JSON makes no copies of them, and are wiped.

**Nobody has tried yet:** a real website, a real security key, GitHub with `refs/doma/keys` and a deploy key, a real export of 1Password, a real `cargo publish`, and how long Argon2 takes on the ThinkPad.
