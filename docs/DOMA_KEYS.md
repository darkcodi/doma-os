# Doma Keys

One place for everything secret: logins, passkeys, one-time codes, SSH keys, tokens, the `.env` values of projects, notes, and the passwords that apps save. The first half says what you get from it. [The second half](#inside) is for whoever changes it.

The owner [chose it](SECURITY_OPTIONS.md#f-doma-keys) on 30 December 2026, with its pictures. How it works inside was decided by the agent on the same day and is [proposed](DECISIONS.md#filled-in-by-these-docs). Three readers then attacked the design, and this page has what came of it.

## What you get

- **It opens when you sign in** and has no second password. When the screen locks, it closes.
- **In Firefox,** a click in a sign-in field shows your logins for this site, and the list says for which site it is. It fills in what you choose, and never anything by itself. After you sign in somewhere new, a balloon offers to save the login.
- **`git push`, `ssh` and `gh` use a key without seeing it.** When a program wants one, such as Claude Code, a window asks you: **Once**, **For 4 hours**, or [**Always**](#always) for a program that Doma knows for sure. What you type yourself in Terminal needs no click, as with [root](SECURITY.md#becoming-root).
- **`cargo publish` and your own programs get the value itself,** after a click. `doma keys run -- cargo run` starts a command with the values of the project, so no `.env` has to lie around.
- **A log** says which program used which entry, when, and what you answered. **Allowed now** shows what is allowed until when, and takes it back.
- **Your PC and your laptop have the same entries.** They travel encrypted through the private repository of your profile.
- **It is always the same as 1Password,** if you want that. A password that you make on your phone is here by the time you sit down, and one that you make here is on your phone.
- **24 words on paper bring everything back,** also if both computers are gone.
- **Everything gets in and out:** from 1Password, tables of browsers and other password managers, `.env` files and SSH keys, and out again as an encrypted file or a table.

**What isn't there:** an app for the phone ([1Password can be that](#the-same-as-1password)), sharing with others, attached files, and other browsers than Firefox. 1Password doesn't give passkeys away, so you make those anew on each site.

## Using it

**The window** has your entries at the left by kind, then the list, and the chosen entry below with **General**, **Who may use it**, **Used** and **Earlier values**. A password shows as dots until you click **Show**, and hides again after a minute.

**Copy** puts a value into the clipboard for one minute. It also goes when the screen locks or you close the window, also if Doma Keys itself stays open then. Until then, the program whose window is in front can read it.

**To look at** has weak passwords, those that you use twice, tokens that end within 14 days, new ones that no site has confirmed, and what a lost computer knew. It also says if the 24 words aren't typed, if there are two papers, if your profile has no repository, and if the add-on isn't in Firefox yet. It works that out here and asks nobody on the internet. Only the button **Check for leaked passwords…** asks somebody: [Have I Been Pwned](https://haveibeenpwned.com/API/v3) gets five letters of a checksum for each password, which fit hundreds of others.

**Deleted** keeps an entry for 30 days. **Earlier values** keeps the last 10 of each field, and each one for at least 30 days after another took its place.

**If the screen locks while you type,** what you have typed is sealed, and it is there again after you unlock it.

**Passwords of apps** are Chromium's, Signal's, Mail's and others. The apps look after them, so the window shows them only with **View › Passwords of apps**. An app gets back what it has saved itself. If another program wants it, a window asks.

### In and out

**Import…** takes an export of 1Password (`.1pux`), a table (CSV) of Firefox, Chrome, Bitwarden, KeePassXC and others, the `.env` file of a project, a private SSH key, and an encrypted copy of Doma Keys. It shows what comes in and names what it has to leave out. Then all of it comes in, or nothing does, also if the power fails in the middle.

- **Twice is no problem.** The same file again changes and doubles nothing, and a login that is there already from another program stays one. A newer file brings the new password, and the one before is in **Earlier values**. A value that you have changed here after the file was made stays.
- **A `.env` that Doma Keys has been in already** has names such as `doma://shop/STRIPE_KEY` in it. They are left alone, so they never take the place of the real value.
- **What you have deleted here stays deleted,** and the last page says how many that are.
- **Not in a file of 1Password:** passkeys, because 1Password doesn't give them away. Attached files aren't taken over either. The entry then says **File in 1Password** with their name.
- **The file afterwards:** once the 24 words are typed, the last page offers to delete it, without the Trash, where it would lie around. A `.env` and an SSH key stay where they are used.
- **Two add-ons in Firefox** would both offer your passwords. So turn off the one of 1Password there, or keep Doma Keys out of Firefox for now with one click (`keys.firefox = false`). **Until Firefox has started with Doma's add-on,** the last page says the opposite: keep the other one, because nothing else fills in your passwords. 1Password on your phone isn't touched, and the last page has the way to [keeping both the same](#the-same-as-1password).

**Export…** saves an encrypted copy, a table for another password manager, or your SSH keys as files. A window of its own asks before everything goes out at once. Only the 24 words open the copy, so it needs them first, and **Import…** brings it back without undoing anything newer. If a part of the copy is damaged, the rest comes back, and the last page says how many entries are missing. The table has the name, website, user name, password, one-time code and note of each login and nothing else, and the window says how many entries have no place in it. At most 20 SSH keys go out in a minute, and the others stay ticked for the next click.

**Generator…** makes a password by length, digits and signs, and leaves out letters that look like others. The usual one has 20 letters. **Copy** puts it on the clipboard for a minute, also if you close the window.

### The same as 1Password

**Tools › 1Password…** keeps Doma Keys and 1Password the same, in both directions. It is off until you turn it on there. As long as Doma Keys is empty, its window has a button for that, too. **Nobody has seen this with a real account yet.**

**It goes through the app of 1Password on this computer,** so Doma keeps no password of it and downloads nothing. You need 1Password from Software, open and signed in. In its settings, under **Developer**, turn on **Integrate with 1Password SDKs**. In Doma you type the name of your account as it stands in 1Password at the top left. Then 1Password asks whether *Doma Keys* may look, and you say yes as you unlock it. It names the program `doma-keys-link`.

**After a screen lock, 1Password never asks by itself.** By itself, Doma lets it ask only after you sign in to the computer, as after a start, and at most once in 24 hours. While you are there, Doma looks every 2 minutes, and that keeps the yes alive. Once the screen or 1Password has locked, the status bar and the window say so, with the button **Ask again**. Until you click there, everything in Doma Keys can be used, and what changes waits on both sides. A click into a field of a site where nothing fits asks, too, once after each unlock. After a no, only the button does.

Before anything changes on either side, you see the numbers: *296 come from 1Password, 3 logins go to 1Password, 12 are the same on both sides already, 4 get what 1Password has, 1 is newer here*. The boxes below say which vaults take part. **Start** begins, and one window asks before your logins leave for the first time. With 400 entries, the first time takes about half a minute, and it goes on without the window. **Cancel** forgets the sign-in, and nothing has happened. Right after the start, the window says what to do with the add-on of 1Password in Firefox.

**Afterwards, the status bar says how it is:** *Same as 1Password, 14:05*, or *3 changes wait for the network*. If you have changed a password only here, it says *1 differs from 1Password* some seconds later, and a click there leads to the list. A small phone in the list marks each entry that 1Password has, too. If only you can say how it goes on, one balloon says *1Password needs you*, at most once in 24 hours, and **To look at** says what for.

- **From your phone:** when you click into a field to sign in, the list shows at once what is here, and Doma looks in 1Password, too. If nothing fits, a small list says *Looking in 1Password...*, and if there is nothing new, it goes away again. A login that you have just made on the phone comes in below what is there. If you have just changed a password there, you get the new one, unless you click in the list before the answer is here. While you work and 1Password lets Doma in, it also looks every 2 minutes, and right away after sleep and when the network comes back.
- **From here:** a new login goes to 1Password after 5 seconds, into your own vault and never into a shared one. A password that Doma has made for a site goes there once you click **Save** after the sign-in, or **Use it** in **To look at**. **Another password for a login that is there already goes only once you have [tried it](#the-trial-with-a-login-that-nobody-needs).** Until then the window says *You changed it here. Change it in 1Password, too*. SSH keys, tokens, projects and notes that you put in here stay here, and so does a login that has only a passkey.
- **Nothing gets lost.** If you change the same password on both sides, the later one counts, and the other one is the first under **Earlier values**. What you delete there is in **Deleted** here for 30 days. What you delete here goes into the archive there, and never further.
- **What is only in Doma stays,** also when somebody tidies up on the phone. If the login there is deleted, an entry with a passkey of Doma or with your own SSH key stays here, and says so.
- **Who brings something back has it everywhere again.** Out of **Deleted** here, it is made anew at 1Password, because only 1Password's own apps take something out of the archive. That counts also if you had put it into the archive on the phone before.
- **Many in one day:** if more than 10 entries were deleted, more than 20 passwords have changed or more than 20 logins would be new there, those wait until you say that it is right. The rest goes on.
- **A vault that you share,** such as that of your family: a new password for a login in there goes there, for everybody. What only you have put into such an entry, such as a one-time code or a note, stays here, and the window says so. An entry that looks like a login in there always stays an entry of its own, because somebody else can put anything into that vault.
- **What is in 1Password's archive** stays in the window here, and Firefox doesn't offer it. What was in the archive before the first look doesn't come, because the app lets nobody read that.
- **Leave a vault out** with a box, such as that of your work.
- **Turn it off** with **Turn off…**, on the first page of the window. All entries stay on both sides, and Doma forgets the sign-in.

**What can't come or go.** The page **Differences** names each such entry and says why, and so does the entry itself. In **To look at** they are three lines at most, and **Ignore** takes them away:

- **Passkeys.** 1Password doesn't even say that there is one. So for a login without a password, the list in Firefox says *no password, maybe a passkey on your phone*. One that you make here works on your computers and not on your phone, and the window that asks says so.
- **Attached files** stay at 1Password.
- **SSH keys come here,** and changes to them don't go back.
- **A few fields** can only be changed in 1Password: a website, an address, and fields of a kind that its app doesn't show to others.
- **Earlier passwords and the star of a favorite:** the app says nothing about them.

**Two computers:** it is enough if one of them does this, because the other one gets everything through your repository. If both do, a computer that hasn't heard of the other one for an hour takes only what is new since yesterday, and the rest after that. The other one may have something later that 1Password doesn't know.

**If something can't be read or kept,** the window names it, and Doma tries again: with the next look, after ten minutes, then every hour, and right away when you click into a field. Everything else goes on.

**Forget earlier values** clears them here. 1Password keeps its own history of each item.

**1Password from Flathub can't do it.** 1Password says itself that [this one works with no other app](https://support.1password.com/install-linux/).

#### The trial with a login that nobody needs

1Password says that a program may change a login with a passkey, and doesn't promise that the passkey is still there afterwards. Nobody can see it from here either. So try it once:

1. In 1Password on your phone, make a login named **Doma test** for `webauthn.io`, with a password, and add a passkey for it on that site.
2. Wait until it is in Doma Keys, and change its password there. Doma sends changes of logins with this name in any case.
3. Look at it in 1Password: the new password has to be there, and so has the passkey. Then sign in at `webauthn.io` with the passkey.
4. If both work, turn on **Change passwords in 1Password, too** in **Tools › 1Password…**. If not, leave it off, and bring the login back with **View Item History** in 1Password.

#### Without the app

There are two other ways, in the same window. Doma then downloads 1Password's own program `op` from 1Password.

- **Doma signs in by itself,** with address, email address, Secret Key and password, and the code if your account asks for one. Then it looks without any app and without a question. But Doma keeps the password and the Secret Key, sealed on this computer. The [terms for 1Password's tools](https://1password.com/legal/api-sdk-terms-of-service) say that no program may keep them outside of 1Password. It is your account, so you decide. Without the box **Stay signed in**, Doma forgets the password, and asks for it again after half an hour without a look.
- **A [service account](https://www.1password.dev/service-accounts)** for a vault of its own needs no password. Your entries have to move into that vault once, your phone has to save new ones there, too, and Doma looks every 15 minutes.

### The 24 words

The first sign-in makes Doma Keys by itself, without a question. But until you have typed the 24 words, your entries are only on this computer, and one forgotten password would lose them. So the first key, import or login that you put in leads to the words. With 1Password, that is the first one that isn't there, too. **Until they are typed, no file goes:** an SSH key that moves in also stays in its old file, and the window says so. **Tools › Computers…** takes the words of the paper that you have from your [recovery key](SECURITY.md#secrets), and makes new ones if you have none.

**There is one paper for everything:** whichever words you type here also become the recovery key of your profile, and from then on **Replace Recovery Key…** in Control Panel leads here. Earlier versions in your repository still need the paper from before, and the window says so. A paper has a mark such as *7C42 9B16 D830*, so you can tell two of them apart. The window shows it below the words, to write down. Control Panel calls the same number **Public key ID**.

**Are there two papers after all,** such as when Control Panel has made another key while Doma Keys was locked? Then **To look at** says so with both marks. Type the words of the paper that you keep, and it opens both. On a second computer, the line can also mean that the changes of the first one are still on their way.

**Without a repository, the words bring nothing back** if the computer is lost, because nothing has left it. The last page says that and leads to Control Panel. They still help if only the password is forgotten.

- **A second computer** needs the words, or a yes on both. Then both show the same 12 digits, and you say on each of them that they are the same. Otherwise somebody with your repository could answer for the first one and get everything that the second one has.
- **A lost computer:** **Remove** makes a new key. The lost one can read nothing that comes after that. **To look at** first asks you to take its SSH key away at GitHub, which Doma can do itself if the token of `gh` is in Doma Keys, and then lists the passwords to change, the important ones first. It can't make the lost computer forget what it has. If its disk is encrypted and it was off, nobody can read them, and one click says so for all.
- **A new computer** shows whose entries it has found, when they were written, and which computers are in there: *Are these all yours?* If it has the name of a computer in there, it takes the place of that one, and a box says that the other one was lost or stolen. After the setup of a new computer, **To look at** asks that. If it gets that name only later, because your setup came to it from the repository, it keeps its old name in this list until you have removed the other one.
- **Both are lost:** a new computer needs the words and the address of your repository. After you have typed the words for the first time, **Let the paper find your repository** lets them read it at GitHub. The [setup](INSTALLER.md) has a field for them right below the address: they open the repository, the passwords of your profile and Doma Keys, all with one typing. **Whoever finds the paper with the address on it has everything.** You can leave the address out and remember it.
- **The paper is lost, or somebody has seen it:** **Make new words…** in the same window. The old words then open nothing that comes afterwards.

If your repository can be read by everybody, nothing leaves the computer. Doma checks that each time before it sends. A server that only speaks SSH can't be asked, so there you tick *Only I can read this repository*.

### Passkeys

A passkey signs you in at a website with a click, and there is no password that somebody could steal. Firefox has none of its own on Linux.

- **When a site wants to make one,** a window asks: *Make a passkey for shop.example?* It goes into your login for that account, or into a new one.
- **When a site wants one,** the window has your accounts there. Some sites offer it in the list at the field for the user name instead, as *Passkey: sam*.
- **Use a security key** in that window leads to Firefox's own question, for a key that you plug in. If Doma Keys has nothing for a site, Firefox asks at once, and with Doma Keys turned off as well.
- **Closing the window is a no,** and the site can't ask again by itself. Only your next click in the page can. A page that loads itself again and again gets three windows in a minute, and then none.
- **If a site has lost a passkey,** because its server failed or you closed the page too early, it still shows up there. **Edit…** in the window of Doma Keys has **Remove** beside it. It stays under **Earlier values**.
- **While you have a passkey for an account,** a site that knows it doesn't get a second one. If a site has forgotten to say so, you have two, and the list shows the day of each, or the time if both are from one day.
- **Before the 24 words are typed,** a passkey is only on this computer. So keep the password of such an account, too. Websites hear whether a passkey is on another computer already, because some offer to take the password away then. A new one never is.
- **In the archive of 1Password,** a login keeps its passkey, but the list has it only if the site asks for that very one.

### Git, `gh` and SSH

- **SSH keys** move in with a button in the window. Doma signs in with the key at a server that takes it, then removes the private file and leaves the `.pub`. If the server can't be reached, the file stays, and you can move it again later. If no server knows the key, or Doma knows no server to ask, nobody has shown that it works from there. Then the file stays, too, and **Take the file away** removes it if you want that. It also stays if `ssh` asks another agent there, such as the one of 1Password (`IdentityAgent` in `~/.ssh/config`), because `ssh` wouldn't find the key any more. The window says which line that is. Your `~/.ssh/config` works unchanged. Only `ssh -i ~/.ssh/work` needs the end `.pub` from then on.
- **Doma's own key for your profile,** `~/.ssh/doma_ed25519`, always stays in its file. If you have chosen another key for that, Doma goes back to its own first, and that one has to be at your Git host already.
- **The window names the server** only if that has proven who it is. The branch and the number of commits are what Git says. A yes counts for this key, this account and the key of this server, and for no other.
- **What you type yourself** needs no window: `ssh`, `scp`, `git push`, and what `gh` does every day. It is good for one sign-in at the server that you typed. A hook of the project could take that one, and the next asks. What needs no server, such as `git commit`, is good for none, so a hook below it always asks. `ssh` through another computer (`ProxyJump`) asks for that one, too. So does a `git` or `ssh` that isn't the one of the system or of your apps, such as another version in `nix develop`.
- **Signing commits** is off. A box at each SSH key turns it on, on all of your computers. `git commit` and `git tag -m` then need Doma Keys. What you type needs no window, and a yes for pushing covers the rest. Your own settings for signing stay and go first. Root and other accounts on this computer can't use your key, so they need `git commit --no-gpg-sign` then. If your NixOS settings start another SSH agent, the box does nothing. A signature for anything else than Git (`ssh-keygen -Y sign`) is always a question of its own.
- **`ssh-add FILE`** puts a key in, too, after a question. The file stays where it is.
- **Nobody there?** The question closes after 100 seconds, because GitHub hangs up soon after. A balloon says what was wanted, also if the screen was locked. It has no **Allow**, because another program could fake that click. What you type while it is locked says so in the terminal.
- **Don't allow** counts for this `ssh` or `git`, also if another of your keys fits at that server. So one push is one window.
- **While it is locked,** `ssh` still sees your keys, under names such as *PC, in Doma Keys, which is locked*. So an agent doesn't think that its key is wrong and make another one.
- **`ssh -A`:** requests that come from another computer are always refused, and are in the log, up to 8 different ones for each `ssh`. More would only push older lines out.
- **`gh`** has one token for everything. **For 4 hours** and **Always** cover reading, and issues, pull requests, comments, labels, releases and runs. Everything else asks each time and says what it is, such as adding a key, inviting somebody or making a repository public. Doma reads that from the request itself. `cargo publish` asks each time, too.
- **One command of `gh` is one question,** although it asks GitHub several times. The first time, it often only reads. So the window says what the yes is good for, and not what comes first. **Once** counts until this `gh` ends. For any other program that uses its way, and for a `gh` out of `nix develop`, it counts for a minute. The log says once that a command reads and once that it changes something, also for a `gh run watch` of an hour.
- **What `gh` can't do any more:** `gh auth token` prints *kept-in-doma-keys*. A script that needs the token itself takes `doma keys get gh`, which asks. And where `gh repo clone` starts Git over https for a private repository, GitHub refuses that word. `gh config set git_protocol ssh --host github.com` has it use your SSH key. If `gh auth login` has set up Git for you, the move changes that line in `~/.gitconfig`, so `git pull` and `git push` over https go on.
- **`gh auth login` and `cargo login`:** the first one puts a new token into a file or the keyring again, `doma keys status` says so, and `doma keys move gh` moves it. The second one puts the new token into Doma Keys, after a question.
- **A token of `gh` that ends can't move.** Newer versions of `gh` get one for a few hours and renew it themselves. Only one program on one computer can do that, so Doma Keys, which is on both, needs one that stays. `doma keys move gh` says how you get it: `gh auth refresh --expiring=false --hostname github.com`. Nobody who reads your files finds that one.
- **Git over https** asks Doma Keys only where a server wants a password. Git gets to see that one, so a window asks, also if you typed the command. For GitHub it is the token of `gh`, unless there is one of its own. While Doma Keys is locked, it can't say which servers it knows. Then Git asks your other helpers, or you.
- **AWS, Docker and Podman** ask Doma Keys once you have moved their keys with [Keys in your files](DESIGN.md#keys-in-your-files). They get to see them, so a window asks. `docker login` puts a new password in, after a question.
- **`cargo publish`** asks once at crates.io. At a registry of your own it asks twice, because Cargo first wants to read there, and Doma can't know whether everybody may.

- **How many windows?** Up to two for each agent every 4 hours: one for pushing, and one for `gh`. They use two different keys, so one yes doesn't cover both. Three agents for a whole day are up to 12. After **Always** there are none for that key at that server.

### Always

**Always: the same, whenever Claude Code wants it** is the third choice in the question. After that, this program uses this key at this server without a question: in every session, after a restart, and after an update of Doma or of the program.

- **Its price:** every program of yours can start Claude Code, and so use the key. A hook, a text that it reads or `claude -p` is enough. The key itself never leaves Doma Keys, and each use is in the log with *Always*.
- **For which programs:** only for those from nixpkgs that you have installed with Doma, in any version. Doma proves at each use that it is the real one, and that nobody has put other code into it, such as with `LD_PRELOAD` or `NODE_OPTIONS`. **Not for the one of Claude's own installer or of npm,** because every program can replace a file in your home folder. Not for shells, `git`, `ssh` and languages either, and not in a container.
- **Never below or above a builder.** If npm, Cargo, make or something like them is anywhere between the desktop and the key, it asks as before. So a build script that starts Claude Code gets nothing by that. It also asks if whatever has started the program has ended, except for a service of systemd and for tmux.
- **Never for** `cargo publish`, what `gh` does beyond everyday work, a server that hasn't proven itself, a commit that Doma can't read, an entry with **Ask every time**, and whatever the program gets to see.
- **It is for one entry, one account and one key of the server.** If one of them is another one, a window asks. At a server of your own, the yes is for everything that the account may do there, and the window says so.
- **You take it back** in **Allowed now** or in **Who may use it** of the entry, at once, also while the program isn't running. **Ask every time** takes it back, too. As long as there is one, [Security Settings](DESIGN.md#security-settings) has a line that leads there.
- **Only on this computer.** It isn't in your profile, because every program can change that. A new installation asks again.

### In a terminal

`doma keys` is for you and for the programs that you start. It never says more than you allow, and logins don't show there at all.

| Command | What it does | Asks |
| --- | --- | --- |
| `doma keys status` | Whether it is open, what is the matter, and whether `gh` and Cargo get their tokens from here | |
| `doma keys list` | The names of SSH keys, tokens and projects | |
| `doma keys run -- cargo run` | Starts a command with the values of the project in this folder, or with what its `.env` names. `--file .env.production` takes another file, and `--entry shop` one entry | Yes |
| `doma keys get shop/DATABASE_URL` | Prints a value | Yes |
| `doma keys add "Claude API"` | Puts a token in, from a pipe or typed. `--project` makes it a value of this project, `--for docker:ghcr.io` says which program looks for it, and `--replace` takes the place of another one | Only a program, or if there is one already |
| `doma keys move gh`, `move cargo`, `move .env` | Moves tokens and keys out of their files, and says what it changes. `--back` puts them back, and `--dry-run` changes nothing | As `add`. The way back always |
| `doma keys unlock`, `doma keys lock` | Opens it with your password, also over SSH, and closes it | |

**What `run` is good for:** no value lies in a file, and none stands in what an agent reads and keeps. If the command crashes, systemd hears nothing of it, because it would write all values into the journal. `ulimit -c unlimited` inside of the command brings that back. Where the output goes into a pipe or a file, each value in it is *<hidden by Doma Keys>*. Values with fewer than 6 letters aren't hidden, and a program that writes one in another way, such as in Base64, shows it. **It doesn't keep values away from the program that it starts,** or from others of yours that look into it.

**A `.env` after a move** has a line such as `DATABASE_URL=doma://shop/DATABASE_URL`. Libraries that read such files leave a value alone that is in the environment already, so `doma keys run` in front of the command is all that changes. Docker Compose with `env_file` reads the line as it is. If a name stands twice in the file with two values, nothing moves until you have left one of them.

### Turning it off

`security.doma-keys = false` in the profile removes the add-on, the SSH agent and the way for `gh`, after an activation. The window, `doma keys` and the passwords of apps go on working, because apps have no other place for them. `keys.firefox = false` turns off only the add-on. With `keys.close-with-screen = false`, it stays open while the screen is locked. **Tools › Options…** in the window has these three switches.

**Tools › Put everything back…** undoes the moves: it writes SSH keys, tokens and `.env` values into the files that they came from, and takes out what a move has written into other settings. Each entry remembers its place, and the public halves in `~/.ssh` say where each key was on this computer: `id_ed25519` is another key on nearly every one. A key whose name is taken here goes beside it, such as `id_ed25519-laptop`. SSH keys that were never in a file stay, and the window says how many. There is no way back for the keys of AWS, Docker, Git, npm, PyPI and Hetzner: `doma keys get` prints each one. It never writes over a file, takes nothing out of Doma Keys, and can be done twice. Before an activation turns Doma Keys off, and before [History](DESIGN.md#history) goes to a version without it, Doma says what isn't there then and offers that button. Passkeys can't come along, because they work only with Doma Keys. This counts for each of your computers, because the setting travels.

### If something is wrong

Signing in never waits for Doma Keys longer than 3 seconds and works without it. `doma keys status` says what is the matter. `doma keys unlock` opens it from a terminal, also over SSH.

If the password was changed while it was closed, or the file that opens it is damaged, a window comes once after the sign-in. It takes the old password or the 24 words. If you have neither, **Start anew** puts everything aside, deletes nothing, and makes an empty one.

**You remember the old password after you have started anew?** Everything is still there, and root can bring it back. These lines put the new one aside instead. Restart the computer afterwards and sign in, and the window asks for the old password.

```sh
sudo systemctl stop 'doma-keys*'
sudo -i
cd /var/lib/doma-keys
ls -d before-*                  # The number is the time in seconds. Take the folder that you want
mkdir before-anew
find . -mindepth 1 -maxdepth 1 ! -name 'before-*' -exec mv -t before-anew {} +
find before-1798639200 -mindepth 1 -maxdepth 1 -exec mv -t . {} +
```

## Inside

Seven parts share the work, and only one of them ever opens an entry.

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
    service -->|"what to do"| onepassword["doma-keys-1password,<br/>a user of its own"] <--> op["The app of 1Password,<br/>or op"] <--> phone["1Password,<br/>your phone"]
    link["doma-keys-link"] -.->|"makes the connection to the app"| service
    profile["Profile service"] <-->|"sealed files"| service
    profile <--> repository["Your repository"]
```

| Program | Runs as | What it does |
| --- | --- | --- |
| `doma-keys-service` | `doma-keys` | Has the vault, and is the only one that opens an entry. No network, no rights, nothing swapped to a disk, no debugger |
| `doma-keys-sign-in` | root, started by PAM | Hands over the password of the sign-in and of `passwd`, and ends after 3 seconds at the latest |
| `doma-check-password` | the owner, started by the lock screen | Has PAM check the password, and then hands it over in the same way |
| `doma-keys-github` | `doma-keys-github` | Between `gh` and GitHub. It gets the token for one request, after the question |
| `doma-keys-1password` | `doma-keys-1password` | Between the service and 1Password. Talks to its app or starts `op`, does what the service says, and ends when that hangs up. This one and the one before are the only parts with a network |
| `doma-keys-link` | the owner, as a part of the session | Makes the connection to the app of 1Password and hands it over. It never sees what goes through it |
| `doma-keys-desk` | the owner, as a part of the session | Shows the list at a field, opens the window, and hands the service its connection to the session bus. It never gets a value |
| `doma-keys` | the owner, started by the session | The window |
| `doma-keys-firefox` | the owner, in Firefox's room | Carries messages from the add-on to the service. It decides nothing |
| `doma-key-reader` | the owner, started by the window | Reads one file for an import, without any rights, and ends |
| `doma-key-look` | the owner, started by the guard | Reads what is about to be pushed or signed. The service can't read the owner's files, and root shouldn't |
| `git-credential-doma`, `cargo-credential-doma`, `doma keys` | the owner | Small helpers. They ask, and hand on the answer |
| `docker-credential-doma`, `doma-aws-key` | the owner, started by Docker, Podman or the AWS command | The same for keys that [lay around](SECURITY.md#keys-that-lie-around) |
| `doma-key-move` | the owner, started by `doma keys` | Moves the token of `gh`. Only this one may open its file while that is [protected](PROTECTED_FILES.md), and it says no value |

| Folder | What is there |
| --- | --- |
| `crates/keys` | **Read it first.** Entries, messages, who may ask for what (`rights.rs`), the words of each question (`uses.rs`), the client, and a made-up Doma Keys with the content of the pictures for every test and virtual screen |
| `crates/vault` | Entries with earlier values, sealing, merging two computers. No window, no service |
| `crates/key-import` | Reads files of 1Password, tables, `.env` files and SSH keys, in the program `doma-key-reader`. Knows nothing of the vault |
| `crates/one-password` | [The same as 1Password](#inside-the-same-as-1password): how two sides become one (`look.rs`, `merge.rs`), when it looks, how its app is asked (`app/`), how `op` is started, and a made-up one of both for tests |
| `crates/key-programs` | The SSH agent, what Git is about to do, `gh`, `cargo`, `doma keys run` |
| `crates/addon-signing` | The tool that has Mozilla sign the add-on, if somebody wants that. It is in no system |
| `services/keys` | The service: sign-in, lock, doors, questions, passwords of apps. `trial/` has a small NixOS to try it in |
| `services/keys-firefox` | The add-on (`addon/`), the messenger, what fields are for, passkeys. `loader/loader.js` has Firefox load it at each start, and `examples/` tries it in a real Firefox. Only these two folders and that one file may have JavaScript |
| `services/keys-github` | The part between `gh` and GitHub |
| `services/keys-1password` | The part between the service and 1Password, and `doma-keys-link` |
| `services/keys-commands` | `cargo-credential-doma`, `git-credential-doma`, `doma-key-look` and `doma-key-move` |
| `services/key-helpers`, `crates/loose-keys` | The helpers of AWS and Docker, and [Keys in your files](DESIGN.md#keys-in-your-files), which moves such keys in here |
| `apps/keys`, `apps/keys-desk` | The window, and the part on the desktop |
| `nix/modules/doma-keys.nix` | The service: its user, its sockets, and PAM. `doma-keys-commands.nix` has the part between `gh` and GitHub and what Git asks, `doma-keys-ssh.nix` the SSH agent, `doma-keys-1password.nix` the part between the service and 1Password, and `firefox.nix` the policy |

## Doors

systemd makes the sockets in `/run/doma-keys`, where only root can put anything. So no program can take the place of the service, and a password waits there while the service still starts.

| Socket | Who can connect | Language |
| --- | --- | --- |
| `sign-in` | root | One line, `signed-in <user>` or `changed <user>`, then the password (at most 512 bytes) until the sender closes its half. The answer is `taken` |
| `owner` | the owner | `crates/keys`: four bytes with the length, then JSON. Open files go along with the first byte |
| `ssh` | the owner | The protocol of the SSH agent. `SSH_AUTH_SOCK` leads there, unless it is set already |
| `gh` | the owner | HTTP from `gh`, which `doma-keys-github` answers. It ends after ten quiet minutes, and the next `gh` starts it again |
| `github` | `doma-keys-github` | As `owner`, with one request: a token, with the process of `gh` as an open file |
| `1password` | `doma-keys` | `doma-keys-1password` answers there. The service is the one that asks, so this door leads out and not in |
| `firefox/socket` | the owner, and the room of Firefox | Messages of the add-on, as Firefox frames them |

**Who speaks.** The kernel says who has connected, and that isn't enough: a bad program can connect, leave the connection to a child, and turn into the real window with `exec`. It is still the same process, and now it runs Doma's own file. So two things have to come together (`crates/keys/src/door.rs`):

1. **Each message is from the process that has connected.** The kernel says that for every piece of it (`SO_PASSCRED`), and the child is another process.
2. **It has sent back a random number** that the service sent after it had looked. What was sent before the `exec` can't know that number.

**The profile service** is the only one that systemd starts and not the session. For it, these two things are the whole proof, together with its own unit and Doma's own file.

The other way round, **every program looks at who listens** before it says a password. Only root can make that socket. `DOMA_KEYS` and `DOMA_SCREEN` lead a finished build nowhere. Otherwise one line in `~/.profile` could send the password of the sign-in to a false service.

**A stranger that the session manager has started isn't a part of Doma,** whatever it turns into later. It gets a limit from the kernel that nobody can raise again and that stays with everything it starts or becomes (`doma_who::MARK`). An app that ran before the update gets it when the session manager is replaced.

At most 64 programs are connected at the same time. Doma's own parts have places of their own.

A socket has one user who can connect (`doma.keys.sockets` in `nix/modules/doma-keys.nix`), and systemd names it for the service (`socket-owner`). So the service knows which language is spoken where, and a new socket is one line.

**Rooms** get only the folder `firefox`, and only those whose app is a Firefox. The app can't choose its ID.

**Old and new meet here,** because an add-on, a window or a command can be older than the service. So requests, fields and events may be added, and never renamed or removed.

## Keys and files

```text
password ─ Argon2id ─► opens a slot ─► main key M (random, never changes)
                                        ├─ HKDF ─► P: this computer's own key, and its copy of the vault key V
                                        └─ HKDF ─► A: the passwords of apps
24 words ─► recovery key ─► V, in the repository
                        └──► M, in a file that never leaves this computer
V ─► every entry
```

**Two keys, because a locked screen closes only one half.** Then the service forgets M, P, V and the entries, and keeps A. Mail goes on getting messages.

Everything is in `/var/lib/doma-keys`, which only this user can open. It is kept across restarts with the rest of the system's state. Each file is written beside the old one, synced, and put in its place, and then its folder is synced. Only then somebody hears that it is done, because they may delete an old file after that.

| File | What it has |
| --- | --- |
| `second/`, `set/second/` | The second copies of `computer`, `trusts`, `vault-key`, `for-the-words` and `apps/`, and of all entries, the list and the key in `set/`. [Below](#files-that-are-there-twice) |
| `slots.json`, `slots.last.json` | `{"version": 1, "slots": […]}`: M for each password that opens it. Memory and rounds of Argon2, a salt of 16 bytes, M sealed with `doma-keys slot 1` and these three numbers, and the start of the computer in which it was made. The second file is the last one that a sign-in has used. If the first one is gone, empty or cut off, it opens with the second, and the first is written again |
| `for-the-words` | M, encrypted for the recovery key. So the words also bring back the passwords of apps on this computer. If it is gone, too, the words still open `set/`: that stays where it is, everything else is put aside, and a new M begins around it. So a full disk or a power cut in the middle leaves something that the words open again |
| `arrive` | From the setup of a new computer, for the first sign-in: the entries of the other computers, sealed with the password of the account |
| `computer`, `trusts`, `vault-key`, `seen` | The key of this computer from `crates/secrets`, whose keys it trusts, V with its generation, and which set it has seen last. All sealed with P. `vault-key` is a list: an earlier V stays in it until the last file under it is sealed anew. So a power cut or a full disk in the middle of a removal closes nothing. The first three are there twice. If `seen` is damaged, the next set counts like the first one |
| `set/` | The same files as in the repository, without the mark. `set/found` is the set of other computers, before this one belongs to them. `set/newer/` has what a newer Doma has written |
| `apps/<32 digits>` | A password of an app, sealed with A |
| `here.sealed` | What stays on this computer: last uses, which key a server takes, sites that shouldn't be saved, hints that were ignored, which files the keys were in and until when, when this computer first saw that something is deleted, and what somebody has half typed. Sealed with P. Uses while it is locked get in there afterwards |
| `one-password.sealed` | Which way leads to 1Password, with the sign-in if there is one, and when 1Password and the balloon about it have asked last. Sealed with P, and it never leaves this computer |
| `one-password-known.sealed` | Which version of each item is here, which vaults stay away, and that you have said **Start**. The same. If it is lost, the next look reads everything once more and asks once more |
| `check` | Nothing, sealed with M. It tells whether a key is the right one, such as the one that systemd has kept |
| `before-<seconds>/` | What **Start anew** has put aside, or the 24 words when no main key was left. Doma never reads or deletes anything in it, and [you can bring it back](#if-something-is-wrong) |
| `old/` | The files of oo7, and a list of what oo7 had last. Sealed with A |

#### Files that are there twice

A disk can damage a file, and nothing brings these back: the key of the entries and that of this computer before the 24 words are typed, the entries before another computer has them, and passwords of apps at any time. So each of them has a second copy with the same bytes, sealed in the same way (`crates/vault/src/twice.rs`).

- **The second copy is written first.** So a power cut always leaves one whole copy, and the second one is never older than the first. It can't bring back a computer that was removed, or a key from before that. If the disk is full, what was there before stays in both places.
- **Whoever reads one compares both.** The first one counts if it opens. If it doesn't, the second one counts and takes its place, and the journal says so.
- **If both are damaged,** Doma Keys says that it is damaged, and nothing is written over them. With the 24 words, this computer gets a new key of its own, and the entries open again.
- **An older Doma** only knows the first one. What it has changed counts, and the second copies follow at the next sign-in. If the first copy of a key gets damaged before that, the second one doesn't count.

These have one copy: `here.sealed`, `seen` and `check`, which close nothing if they are gone, the way to 1Password, and the files of oo7, whose passwords are in `apps/`. `slots.json` has the last good one beside it. **Both copies are on one disk.** If that is gone, only the words and your repository are left.

**Slots.** Argon2id takes 64 MiB, one lane, and as many rounds as last 400 ms on this computer, from 3 to 12. There are two slots while a password changes: if the power fails before the disk has the new account password, the old one signs in and has to open this, too. The next sign-in after a restart removes the one that wasn't used.

**A key is never made while there is something that it wouldn't open.** The state is `New` only if the whole folder is empty, apart from what was put aside. If entries are there and no usable slot, or if the folder can't be read, it is `Damaged`: apps hear that it is locked, and nothing is written or deleted. And it is `Open` only once `slots.json` is on the disk. With a full disk, a new one isn't made and says why, and one that is there opens as always. It tries first whether there is room, so the disk can't get full halfway.

**The password of the account** is stored with yescrypt at a cost of 8 (`rounds` in `nix/modules/doma-keys.nix`, and the installer has the same). A guess there takes 128 MB and about 150 ms, before it was 16 MB and 20 ms. Otherwise the file with the accounts would be the easier place to try it. A password from before keeps its cost until it is changed.

**A sealed file, version 1.** Entries, `mark`, `apps/…`, `computer`, `vault-key` and `here.sealed` all look like this:

| Bytes | |
| --- | --- |
| 12 | `DOMA KEYS 1` and a line break |
| 8 | The name of the key: the start of SHA-256 over `os.doma keys, name of a vault key, 1`, a line break, and the key |
| 24 | A random number |
| The rest | XChaCha20-Poly1305. Inside are four bytes with the length, highest first, the JSON, and zeros up to a multiple of 512 bytes (4096 for more than 4 KB) |

What is signed along is `os.doma keys, file, 1`, a line break, and the path of the file. So nobody can give one entry the name of another. A file that says `DOMA KEYS 2` is from a newer Doma: it stays as it is, and the window says so. It lies in `set/newer/`, beside the entry that is here, because that one can have a change that nobody has sent yet. It goes on to the other computers as it is, and after the update of this one, both become one. **It counts only in a whole set that one of your computers has signed,** because everybody with the repository can write that line, and nobody could change the entry any more after that.

**An entry** is `{"kind", "made", "fields": {"password": [{"at": {"time", "by"}, "text"}, …]}, "deleted", "forgotten"}`, the newest value first. `forgotten` has, for each field, the time of the value that counted when the owner chose **Forget earlier values**. So a change that this computer hadn't seen yet stays. `crates/keys/src/entry.rs` has the names of all fields. A field that nobody knows counts as secret and is kept, because a newer Doma on the other computer may have made it.

**One file that doesn't open in either place** is left out and named in **To look at**, and the rest goes on. The other computer brings it back.

**The set** has `entries/<digit>/<31 digits>`, `secrets/keys.toml` (the computers and the recovery key), `secrets/vault.age` (V for each of them, signed) and `mark`: who wrote it, when, a counter, and a checksum of what belongs to it.

## Sign-in, lock, sign-out

1. **PAM checks the password first.** Only then `pam_exec` starts `doma-keys-sign-in`, so a wrong password never gets here, and none is ever used to make a vault. The rule is `optional`. If the service hangs, the sign-in takes 3 seconds longer. An account without a password, as in the live image, doesn't have the rule. If your own settings add another way to sign in, such as Kerberos or a fingerprint, the right password still opens Doma Keys. Whoever signs in without that password gets the window, which asks for it once.
2. **The service says `taken` at once** and opens the slot afterwards. Whoever asks meanwhile waits.
3. **The desk hands over the session bus** as an open connection. So the service answers apps itself, and no program of the owner has the passwords of all apps in its memory.
4. **While it is open, systemd keeps M** in a sealed piece of memory (`FDSTORE`). If the service is replaced or crashes, it opens again without a password. After a lock, only A is kept there, and the names of the SSH keys.
5. **The screen locks:** windows get a second to hand over what is half typed (`Closing`), and what hasn't been sent is sealed for the way. Then SSH keys, tokens and projects that a permission of the guard still covers stay in memory until that permission ends, so agents can work on. Nothing else can be used, seen or asked for, and no window opens that nobody could answer (`Question::quiet`). The names and public halves of SSH keys stay, because they are no secret. Whoever unlocks the screen within that second finds it open.
6. **How it hears of that:** from logind on the system bus (`LockedHint`), where no program of the owner can be in between, and from the property `Locked` of the real session manager. The desk brings a second connection to the session bus for that. Only a yes counts: nothing that somebody says there opens anything. If the desk is gone and no new one comes within 10 seconds, it counts as locked. After `doma keys unlock` over SSH, it stays open until that session ends, also if the screen here is locked all the time.
7. **Unlocking the screen:** `doma-check-password` runs as the owner, so it can't get to the socket of root. It asks at `owner`, after PAM has said yes. The service listens to it because the guard says that the real lock screen has started it (`Role::Lock`). It answers at once and opens afterwards, so nobody waits for Argon2 before they see their desktop, and nobody can hold it up with wrong ones. **Unlock…** in the window and `doma keys unlock` have a count of their own each, and take longer after three wrong ones, up to 32 seconds. Other programs can't try a password at all.
8. **Sign-out:** 3 seconds after the last session of the owner has ended, everything is forgotten and taken off systemd's shelf. Those 3 seconds are for somebody who signs in again right away, because PAM hands over the password before logind knows of the new session. The same happens if it is open for two minutes and nobody has a session.

**A new password** comes from `passwd`, also with `sudo`, and makes a new slot while Doma Keys is open. While it is closed, nobody can do that, and the state is `OtherPassword`. What was typed stays on the shelf in stretched form, and becomes a slot as soon as M is there again. If somebody changes it right back, it never does. The same goes for a disk that is full at that moment: it tries again when the screen locks. The window comes once after the sign-in and asks for the old password.

**An update to a system with Doma Keys in the middle of a session:** the next time that somebody unlocks the screen or signs in makes it.

**A closed vault never says that there is nothing.** The same goes for a password of an app that a newer Doma has sealed in a way that this one doesn't know, after a step back in History. An app that hears that makes a new key and writes it over the old one. It waits 20 seconds and then gets the error `IsLocked`. The same goes for a no: the key stays as it is. But Chromium throws away the cookies that it can't read, whatever it hears, so a no to Chromium signs you out of websites.

**Passwords of apps** are an entry each, with the app that has saved it, what the app wants to have back, and the password. The [name of an app](../crates/keys/src/apps.rs) is that of its program or script, and for Electron that of its folder. It is the same after an update, from the Start menu and in a terminal. A tool that hands on what it gets, such as `secret-tool`, counts as the program that has started it. An app that reads or changes its own isn't in the log, because some do that every few minutes, and the log would soon have no room for anything else.

**No app can take the place of the others:** all passwords of apps together may have 32 MB, with their earlier values, because they lie in memory. After that only small ones get in, and what was deleted goes first. A file of oo7 may have 4 MB, eight of them can wait for their password, and what oo7 can't have written stays where it is. Every program can put something there.

**From oo7:** at each sign-in, the desk also hands over oo7's files. The service seals new ones at once and opens them with the password that was just typed. Nobody has written down which app saved those entries. So an app gets without a window what fits its name, such as Chromium what says `chromium`, and from then on the entry is its own. Mail's go only to the real Mail. After 30 days, whatever nobody has fetched is a question for everybody, and a yes makes it that program's own. The window says so. Otherwise a script that runs at night would ask every night.

- **A file that opens with another password** waits, with a line in **To look at**. Until then, an app that finds nothing hears that something is locked. The same goes for a file that couldn't be saved here, because the disk is full.
- **oo7's files leave the home folder after 30 days,** and not before the 24 words are typed, because every program could copy them and try passwords elsewhere. The service keeps them, and **Put everything back…** writes them there again before you go to an older Doma. They have what oo7 had, and open with the password that you had then.
- **oo7 never replaces what is here,** with one exception. If an app has changed in an older Doma exactly what it had there, later than here, and nobody has changed it here, the change counts. That is a visit in an older Doma that goes on here, such as a new token of Mail.
- **An older Doma without the files makes another key** for Chromium. What was here first still counts then, and the other one is an earlier value with a line in **To look at**. Otherwise Chromium's saved passwords would be gone.
- **The update must not stop oo7 in the middle of a session.** Its unit and its line for `passwd` stay in the system, however many updates come. Nothing starts it any more. Doma Keys waits for its name on the message bus, and gets it at the next sign-in.
- **An app that is faster than the desktop** waits, too: `doma-keys-apps` keeps its question on the message bus for up to 30 seconds.

## Who may ask for what

**A program of the owner never gets a value without a click.** The one exception is for [passwords from oo7](#sign-in-lock-sign-out). `crates/keys/src/rights.rs` decides it in one function. Every request is in there, so a new one doesn't compile without an answer.

| Who | How the service knows | Without a question | After a question |
| --- | --- | --- | --- |
| The window | Doma's own file, started by the session | Everything else. A value only for **Show**, **Copy** or **Edit…**, one at a time, of at most 20 entries a minute, and each is in the log | **Export**, letting in a computer, **Start anew**, the 24 words the first time, and **Start** for 1Password. The window has no warning of its own for these, so nobody is asked twice |
| The desk | The same | Shows lists, says what was clicked. No values | |
| Search | The same | The names of all entries, no values | |
| Keys in your files | The same | Puts entries in, and asks whether one has the same value | |
| The profile service | Doma's own file. systemd may have started it, because the message bus does it like that | Sealed files | |
| The lock screen | `doma-check-password`, started by Doma's own lock screen | Opens it with the password that PAM has just said yes to | |
| `doma-keys-github` | Its own user | | A token for one request |
| `doma`, typed by the owner | The guard: only shells are between it and a terminal | Names of SSH keys, tokens and projects. Puts new entries in. Unlocks with the password | Values. Changing an entry |
| Every other program | | The same names. **Lock**, once in 10 minutes | Values. Puts entries in |
| `ssh`, Git and `gh` | The guard: who has started them, whether that was typed, and that each is the system's own file | What the owner has typed, see below | The same for everybody else |
| The portal, for apps in rooms | Doma's own file, which systemd has started, and the greeting | One key for each room | |
| Apps, over the Secret Service | The name of the program or script without its path. If that says nothing, as for Java, the group of the session | What they have saved themselves, and what oo7 had if the name fits | What another one has saved, all of it with one question |

- **"Doma's own file"** is what [the guard](SECURITY.md#becoming-root) finds out as root, with `Guard::who`: the same file on the disk as in an installed system, nothing loaded into it, and **the session manager** has started it. A start by systemd isn't enough, because every program can ask systemd for one, with a false desktop around it that clicks by itself.
- **Typed** is only `ssh`, also below `scp`, `sftp` and `rsync`, `ssh` and `ssh-keygen` below `git`, and `gh`, each of them the system's own file or an app of your profile, and nothing in between. It is good for one sign-in, at a server that has proven itself and to which the typed words lead. If one `git` has started another, as `git pull` does, the words of each have to lead there: a hook of `git commit` can turn into `git push`. `rights.rs` has the chains that look like it and aren't.
- **A token goes only where its entry says.** A project can call its own registry `crates-io`, or bring settings that send Git somewhere else. So `cargo` and Git name the server that they are about to ask, and for another one than in the entry nobody gets anything, and nobody is asked.
- **Whatever touches an entry that is there** asks and names that one by its own title. A program can't say where an entry belongs, whether it asks or whether it signs, and it hears only after a yes that another value is there. Otherwise it could try passwords.
- **The window checks the other half:** like every window of Doma, it opens only on a desktop that comes from the session manager, too (`crates/who/src/session.rs`). That also goes for Search, which knows the names of all entries. The window can't be debugged. Menu commands over `desktop.sock` come only from the real Search, so no program can click **Copy** from outside.
- **What you copy or look at** is on the screen, too. Every program can connect to the socket for Doma's own parts, but only a real part and the portal, which asks you, can read the clipboard and take pictures there. [The portal has to prove which connection is its own](SECURITY.md#what-an-app-sees-of-the-screen). Everybody else gets the clipboard only with the keyboard.
- **No copy of the memory stays behind.** A program could make another one of yours crash, and read what systemd has saved of it. So the window, Search, Mail, `doma keys`, the helpers of Git and Cargo and whatever has the 24 words leave nothing.
- **What the kernel names isn't always there.** A program can give itself another view of the disk, with itself at the place of 1Password. So the guard compares the very file.
- **The 24 words never go over the message bus of your session,** where every program can listen and gets a copy of each open file. Only the name of a place goes there. The profile service comes to it, proves who it is, and hears them (`crates/keys/src/aside.rs`).
- **Balloons do go over that bus,** and every program can read them. They have the name of an account only if the page has said it.
- **What Firefox or Git has got after your click is theirs.** A program of yours that isn't isolated can read what goes through the pipes of another one, and so the login that Firefox fills in at that moment.
- **Values ask even if the owner typed the command,** because a program that was typed can [turn into another one](SECURITY.md#becoming-root) and read what comes out. For `git push` that would only use a key, and is in the log.
- **Logins and notes don't exist for programs.** The answer is the same as for a name that nobody has. For the same reason, no title of a window has the name of an entry, because every program can ask for those, and what the window remembers for the next time has none either.
- **A private key never leaves,** except by **Export** or **Copy** in the window.

## Questions and the log

The service asks through [the guard](SECURITY.md#becoming-root), which has a window that no program of the owner can reach. `crates/keys/src/uses.rs` has every sentence in it, and cleans every name that comes from a stranger.

- **A permission** is for one entry, one sort of use, and one program with everything it starts. At a server it is for the account and the checksum of the server's key, because every program can write names into `known_hosts`. It ends after 4 hours, with the program, or with **Take back**. An update or a crash of the guard ends all of them.
- **[Always](#always)** is in `/var/lib/doma/guard/always.json`, which only root writes, and has no end. `services/guard/src/always.rs` keeps it. Each use proves the program again: its package is real, as for [protected files](PROTECTED_FILES.md#when-something-is-refused), and so is each folder that code in its memory comes from. Claude Code writes libraries out of its own file to `/tmp` and loads them from there, so the guard compares the memory with that file. Only the answer of the guard's own window makes one, and no method on the bus does. A damaged file is put aside, and then everything asks again. An older Doma Keys doesn't see these in its list, because it would show a wrong time. `cargo run -p doma-guard-service --example always -- PID` says what would be wrong with a program.
- **What isn't covered:** a build script, and everything below Cargo, npm, pnpm, yarn, bun, pip, uv or make. These ask in their own name.
- **What asks each time** isn't covered by a permission that runs: a server that hasn't proven itself, `cargo publish`, what `gh` does beyond everyday work, and entries with **Ask: every time**.
- **Passwords of apps** are one question for all of one app: *curl wants to have the passwords of Chromium.* If nobody knows which app has saved something, the window says *Afterwards: It gets this one without a question*, and offers no time.
- **The title and the sentence have only what is certain:** the entry, its server, and what the kernel says. What the program says about itself stands behind *It says:*.
- **The process is held by the kernel** (`SO_PEERPIDFD`) from the moment it connects, so its number can't go to another one.
- **What is proven, and what is only said:** `ssh` hands over a signature of the server at the start (`session-bind@openssh.com`), and what it wants signed later belongs to that connection. For a commit, the service compares the text with the checksum. What a server is asked to do stands in the words of `ssh`, which the kernel keeps, and only exactly what Git sends counts as a push or a fetch. Branches and numbers are only said, by `doma-key-look`.
- **The name of a server** comes from `known_hosts`, where every program can write. So the keys of GitHub, GitLab and Codeberg are built in, and nobody else is called like that. If one of them gets another key, the window says *It says github.com, but github.com has another key* and offers only **Once**, until an update of Doma knows it. The log names no server that hasn't proven itself: *pushed to a server*.
- **A program that only has the name `ssh`** can do something else than its words say. Its question says *sign in* and not *push*, except at those three, where Git is all there is.
- **The log is the guard's,** `Kind::Key`: `program` has the short words (*Push to github.com*), `what` the exact ones, `used` the entry, and `item` its number with the sort of use. Lines about logins, notes and apps are `private`: only a real part of Doma reads them, or `doma` typed in a terminal. `seen` says that the program got the value itself. `doma hit` reads that after a bad crate: what was seen has to be replaced.
- **The log and "used last" stay on this computer.** Otherwise each use would be a commit.

## SSH and Git

- **The agent is Doma's own code** (`crates/key-programs/src/agent.rs`), about 200 lines, and the cryptography is what Doma has for TLS already. It signs with Ed25519, RSA, ECDSA and the new `mldsa44-ed25519` of OpenSSH 10.6. It signs nothing but sign-ins and what `ssh-keygen -Y sign` makes, because nobody could say what a yes to anything else means.
- **It hears only the program that has connected.** Every message is from that process (`SO_PASSCRED`), and who that is gets looked at again for each signature, because a program can turn into another one.
- **The order of the keys:** first the one that this server took last, then those with its name under **Website**. At GitHub, the first key that fits decides which account it is. **A key from a vault of 1Password that you share** comes last, asks once at each server even if you have typed the command, and the window names the vault.
- **A key has one form in here:** a file of OpenSSH without a passphrase and without a name, which is always the same text for the same key. Its origin is `ssh:SHA256:…`. So a key that both computers have is one entry.
- **Moving in** (`move_in.rs`) lets `ssh-add` read the file, whatever form it has, and hand the key to an agent that is there only for that. To try the key, `ssh` gets nothing but the public half and the way to Doma Keys. So a server that lets it in has proven that the file isn't needed any more.
- **Signing commits:** the service writes the public half of the key whose box is on into `/run/doma-keys-git/config`, and `/etc/gitconfig` includes that file. Nothing of yours is changed. `git log --show-signature` knows the signatures by the file `signers` beside it.
- **What stays in its file:** keys on a security key and certificates. `ssh-add -t` is refused, because nobody here would keep that time. `AddKeysToAgent yes` brings nothing in, or each `ssh` would ask.
- **The profile service asks nobody:** its `ssh` has no agent. A source over SSH that only your own key opens can't be fetched once that key is in here.
- **Programs find the agent by `SSH_AUTH_SOCK`,** which is set at the sign-in. So after the update that brings Doma Keys, they find it from the next sign-in on. An agent of your own that is there already stays.
- **Rooms** have no agent.

## Between `gh` and GitHub

**What Doma reads has to be what GitHub gets.** Otherwise a request could say *read* here and *delete* there. So `crates/key-programs/src/github.rs` writes a request with your token anew:

- One server, one length and one token. A second one of each is refused.
- Only headers that are known. `X-HTTP-Method-Override` isn't, and neither is what comes next year.
- No forms, because a server also looks for the method in there.
- The text for GraphQL has each name once, and no name that nobody here knows. Each part of it begins with a word that is known here, so a change can't hide behind something new. What such a text does is worked out by `crates/keys/src/github.rs` in the service. What can't be told is refused without a question.

The token goes only to `api.github.com` and `uploads.github.com`. A request with a token of somebody else, such as from `GH_TOKEN`, goes through as it is, and downloads from other servers get none. If your profile names a proxy (`network.proxy`), it goes through that.

## Firefox

- **Firefox loads the add-on at each start** from `/etc/firefox/doma/addon`, see [Without a signature](#without-a-signature). It is about 460 lines, more than a third of them for passkeys. It looks at a field only after a real click, a key in it, or the key in the toolbar, describes it, and fills it in. Rust decides what the field is for and which entries fit. What somebody types leaves the page only after Rust has said that they sign in there.
- **It finds the messenger** by a link in the home folder, `~/.mozilla/native-messaging-hosts/os.doma.keys.json`, because Firefox looks nowhere else. `doma-firefox-look` puts it into every home folder with a profile, also into that of the room, and replaces nothing. The messenger runs only while there is something to say, and ends a minute later.
- **Only for this site:** Firefox says the address, and the page can't. An entry fits a host and what is below it, never across names that many share, such as `co.uk`, and only with `https` or on this computer itself, where the port belongs to it. A frame gets what fits the frame.
- **The list is a window of Doma,** so no page can cover or change it. It opens only if the window with the keyboard belongs to the Firefox that asks. Its first line says for which site it is, and a row whose entry belongs to another host names that. **The click in it is the consent.** While it is open, the compositor gives it the arrows, Enter and Escape from the real keyboard. Nothing that a program sends counts, and no choice in its first half second. Whoever types on, clicks beside it, scrolls or goes to another window closes it, and Firefox has all keys again.
- **What comes later is at the end of the list,** such as a login that was made on the phone a moment ago. No other row moves. In a field for a new password, **New password…** is the first row, because the first one is what Enter takes.
- **Unlock Doma Keys…** in the list opens the field for the password. If you do nothing else in that window, it closes again, and the page is in front.
- **While 1Password is being asked,** a click in a field for a name or password opens a list also where nothing fits. It has only that line, which nobody can click. The first login that comes counts after half a second, as in a new list. After 8 seconds, or once 1Password has nothing new, the list goes.
- **It isn't in the way:** in every other field where nothing fits, a click opens nothing. Arrow Down always does in a field to sign in with, and the key in the toolbar on every page of the site, also without a field. A click in that list then opens the entry in the window. After Escape it stays away from this field until the page is loaded again.
- **Who the service listens to:** Doma's own messenger below a Firefox that is installed. Any program could put another messenger into Firefox and pass a click on a forum on as one at the bank. Under remote control, Firefox gets nothing. **The number at the key comes after a click in the list,** and not before. Otherwise a false Firefox could go through many sites and read where you have logins.
- **A new login** is offered in a balloon once its field has gone from the page, and not if the field comes back. A program could fake that click. So it only saves what was just typed, and **Replace…** opens a list that no program can click. A login changes at most once in 10 minutes. Whoever mistypes a password and sends it again is asked only about the last one. If it can't be saved, such as on a full disk, a balloon says so. In a private window, nothing is offered. For each site, at most five forms an hour are looked at, because whether a balloon comes says whether a password is right.
- **Not for this site** can be taken back: the key in the toolbar and Arrow Down then have the row *Offer to save here again*. A program could have clicked it in the balloon.
- **A login from a vault that you share** has the name of the vault behind it in the list, because others can write there, also its name and its site. It stands behind your own until you have used it. **New password…** goes there only if you have just signed in with it, and **Replace…** names the vault before you click. Otherwise somebody could put a login for your bank in there and wait for your next password.
- **A code** goes into one field, or a digit into each box where a site has several.
- **A new password that Doma makes** is on the disk before the page gets it, and has no more letters than the field takes. If you miss the balloon, it is in **To look at**, so nobody is locked out by a password that they never saw.
- **Passkeys** are kept in the login, one field for each. The service makes and signs them (ES256, the one kind that every site has to take), and a new one is on the disk before the page hears of it. `services/keys-firefox/src/passkeys.rs` has the bytes of the standard, and `services/keys/src/passkeys.rs` who gets what.
- **A page asks in one of two ways.** Most ask at once, and a small window opens in front of Firefox. It has the site in its first line, takes the keyboard, and hears no click before 0.7 seconds have passed, or longer if somebody was typing. A keyboard or mouse that a program has made answers nothing there. Others wait for the list at a field (`mediation: "conditional"`). The add-on keeps their question and says nothing until somebody clicks that field, so a page that waits for days starts no program.
- **Whatever isn't for Doma goes on to Firefox,** as if there were no add-on: a site that has no passkey here, the site of somebody else, a frame of another site, a page that wants a key at USB or another kind of key. So a page never hears from Doma why it got nothing. Only after a click it hears that there is one already.
- **The add-on promises passkeys only while the service answers,** and asks it each time, and never in a frame of another site. Otherwise websites would offer them first where nobody has any.
- **Secrets for a page** (`prf`, for example to encrypt notes): they are worked out from the key of the passkey, so both computers give the same ones. How that is done can never change.
- **The window says only what is true.** The add-on tells the service at each start of Firefox that it is there. A new Firefox or a new add-on has to show that once before it counts, also after an update. Until then, **To look at**, **Who may use it**, **Options…** and the last page of an import say that it isn't there yet. `nix/modules/firefox.nix` tells the service which pair this system has (`DOMA_KEYS_ADD_ON`).
- **Turned off,** the policy says `blocked`, and nothing loads the add-on any more. Firefox offers to save passwords itself again.

### Without a signature

The normal Firefox installs no add-on that Mozilla hasn't signed. The owner doesn't want to give this one to Mozilla, so Doma does without. At each start, Firefox runs the file `/etc/firefox/mozilla.cfg`, which is made for administrators (*AutoConfig*). Doma's is `services/keys-firefox/loader/loader.js`, about 30 lines that do three things:

1. They run the file of the same name from the package of Firefox, which Firefox would skip otherwise. Settings from there still count.
2. They load the folder `/etc/firefox/doma/addon` as a temporary add-on, as somebody who writes one does by hand under `about:debugging`. Firefox waits for that before its first page, a tenth of a second on a fast PC and never more than three seconds.
3. Once the add-on runs, they turn off Firefox's own offer to save passwords. **If it doesn't run, Firefox starts as always, goes on saving passwords itself,** and one line in the journal says why: *Doma Keys isn't in this Firefox*.

- **Every other add-on still needs its signature.** We have tried it with one that nobody has signed, in the profile, with all switches for that turned off there. Firefox refused it.
- **No program of yours can change any of it.** Both are in `/etc` and belong to root, as the policies do. The file reads nothing from your profile and nothing from the internet, and it has one fixed path in it. A program can do nothing with it that it couldn't do before: it could always start a Firefox of its own, with a false add-on in it. The first line of the list is there for that.
- **A new Firefox can break it.** The file uses parts of Firefox that Mozilla can rename or take away. It works in 162.0.2, and the beta of 163 loads the add-on, too. We try it with each new Firefox, see [Development](DEVELOPMENT.md#the-add-on-of-doma-keys).
- **What you change about it in Firefox doesn't last,** such as another shortcut, or no access to one site: it is a new add-on for Firefox at each start. Its place in the toolbar stays. You can't turn it off in Firefox, where that box is grey. **Tools › Options…** in Doma Keys does that.
- **Only the Firefox of nixpkgs** reads the file, also Extended Support Release and Developer Edition. One that you get from Mozilla or Flathub has no add-on, and saves passwords itself.

**With a signature,** none of these last three would be so. [The way to one](DEVELOPMENT.md#with-a-signature-of-mozilla) is still there, and a signed add-on goes first: then a policy installs it for good, and `mozilla.cfg` isn't there.

## Both computers

**The set is under `refs/doma/keys`** in the repository of the profile, and not a branch: an older Doma would take a branch for the profile, and going back in [History](DESIGN.md#history) must not bring back old passwords.

1. **The profile service carries it,** and the service believes nothing that it brings. It gets the set (`Exchange`), hears what it should be instead, and sends that as one commit on top, never forced. If the other computer was faster, it starts again. It reads no file with more than a megabyte, because a few bytes in Git can be gigabytes afterwards. The code is `services/profile-service/src/carrier.rs`, `services/keys/src/travel.rs` and `crates/vault/src/take_in.rs`.
2. **When:** 30 seconds after a real change (`Send`), at least two minutes apart, and at the sign-out at once. A use is no change. It looks (`Look`) after opening, so at the sign-in and after unlocking, when the window opens, after sleeping, and when a network comes back that was missing. Nothing repeats by itself. On a metered connection, changes wait, and only a look that somebody has asked for goes. What was changed right before the screen was locked is sealed for the way at that moment and still leaves, as long as nobody else has sent something meanwhile.
3. **Two changes become one** without a question. Another field each, and both count. The same field, and the newer value counts, with the other one first under **Earlier values**. A wrong clock can't undo a change, because each change is later than all before it in that entry.
4. **The same thing twice is one entry:** two computers that both took over `gh` or the project `shop` before they knew of each other. Entries of one kind with the same origin become one, and so do logins with the same site, name and password, and the same SSH key. The entry with the smaller number stays, so both computers choose the same one. The value that loses is the first under **Earlier values**, and **To look at** says so once. The other entry keeps its content for 30 days without showing it, because a third computer may have put something into it at the same moment. Two SSH keys that only had the same file name stay two, and so do two items that 1Password has under two numbers.
5. **Private:** `send_sealed` in `crates/history` asks the server as a stranger before each send. If nobody can tell, nothing is sent. A folder or a USB drive has no strangers.
6. **Both began before they knew of each other:** with the same words, they become one set by themselves. The one that finds the other's set can't open it yet, so it only adds itself to the list, and the other one encrypts the key for it. With two papers, nothing happens before the owner types the words of the one that was there first.
7. **One of them doesn't know the other:** you typed the old paper on a new computer, for example, while another one made a new paper. Then each finds the set of the other one in the repository and would put its own back, with every look and for ever. So a computer that has nothing new to say puts the same thing over the same other thing only once, and then waits for a change (`Vault::has_news`). It knows that from itself, and the clocks don't matter. Whatever is new still gets out, and an old copy of the repository that somebody has put back is replaced. The question is under **Computers…** on the one that doesn't know the other, or the new one says that it needs the words. After your answer, both have everything.

The words also make an SSH key (HKDF with `os.doma recovery, SSH key for the Git host, 1`). GitHub gets its public half once as a deploy key that can only read. That is how a new computer reads the repository with nothing but the paper.

**It has arrived** once a later look at the repository brings back what this computer had sent. Before that, the window says that something waits.

**An encrypted copy is the same set in one file,** with the same signatures. So nobody can swap it for one that sends a login somewhere else. It comes back through the same code as the repository.

**Letting a computer in with the digits** is a yes on both sides. The digits come from the name and the keys of the computer that asks, the recovery key, and the keys of all computers that follow from it (scrypt, 50 ms). So whoever has the repository and answers with a set of their own, or a removed computer that shows the list from before, makes other digits. The new computer takes nothing in before the owner has clicked **Both show this number** there, and only from a list that gives the same digits again. Then it believes the recovery key on that list, and whoever follows from it (`crates/secrets/src/pair.rs`).

**The list of computers** can be changed by everybody with the repository, and a line in it counts only if somebody has signed it whom this computer trusts. Nothing else gets into the list here (`Secrets::with_added`), and one that is far too long is left alone. Otherwise somebody could make it longer with each look until nobody could read it any more, and then no password and no words would open this computer. If the file is damaged all the same, the list that both sides had last takes its place.

**Removing a computer** needs no words. A new computer believes what the words have signed, and what a computer has signed that they have let in, or one that was let in by such a computer. **To look at** asks for the words only if that chain is broken: when the last computer is gone that they have let in themselves. Even then, nobody is locked out. A new computer opens the set with the words and says first that it can't tell whose it is.

Each computer signs the set that it writes, because the key alone isn't enough: a removed computer has the one from before. What was sealed with an earlier key counts only in a set that a computer has signed that is still on the list. The same new key is made when a computer comes in under a name that is in the list already, and when the words are changed.

**30 days after deleting** count from when this computer first saw it, and not only by the clock of the other one. If the clock jumps, such as when the network puts it right after its battery was empty, that counts as a week at most. So nothing goes that was deleted a minute ago. A password that was typed on a computer that was off meanwhile, and that no other one has ever seen, isn't gone with the rest: the entry is in **Deleted** for 30 more days then.

**A new installation** types the words once. The setup reads the repository with them, comes in as a new computer while the disk is still whole, and leaves that for the first sign-in in `/var/lib/doma-keys/arrive`, sealed with the password of the account (`crates/vault/src/arrive.rs`). The words are in none of it. The new computer's own SSH key still has to be added at the Git host, before it can send something: the words can only read. Passwords of apps aren't in there, so Mail, Chromium and Signal need a new sign-in, and the last page of the setup says so.

**Passwords of apps stay here.** They open data that is only on this computer.

## What goes in and out

**A file is never read in the window.** `doma-key-reader` gets it as an open file, gives up everything but its memory before it looks at the first byte, and ends after one answer. So a file that takes it over finds nothing else to take, and what the reader had in memory is gone. The window has the entries only until the click on **Import**, and the service writes them all in one step: each file beside its place first, then a list of them, and only then each into its place. After a power cut, the next start finishes what is on that list and throws away what is on none. The import counts as done from the moment when that list is on the disk, and nothing newer is written before what is on it is in its place.

**What is the same entry** (`crates/vault/src/import.rs`):

1. The same number from the same program: `1password:<vault>/<item>`, `firefox:<number>`, `project:<folder>`, `ssh:SHA256:…`.
2. The same site, name and password, or the same key, wherever it came from. Every address of an entry counts, because a browser has another login for each. It then only gets what it didn't have yet.
3. **Two entries that one program has under two numbers stay two,** also with the same password. Otherwise a table would make one of two items that 1Password still has.
4. A table has no numbers, so its rows get one from their title, site and name.

**A change goes by its time.** If a file says when something changed, and what is here is newer, the value of the file becomes an earlier one. A table says nothing, so there the file counts. Values that are in **Earlier values** already are no news. A password that 1Password itself only has among its earlier ones, because somebody uses a passkey there by now, never becomes the one that counts here.

**An SSH key** becomes a file of OpenSSH without a passphrase, whatever form it had. One with a passphrase needs that once. A file with a key that is here already changes neither its name nor its note.

**Weak** is worked out without a list of a million passwords: it counts words that can be said aloud, names, years, rows of keys and repetitions for less than letters that a program has drawn (`services/keys/src/checks/weak.rs`). Eight drawn letters and digits are enough, *horsebattery* isn't.

**Leaked passwords:** the service gives five letters of the SHA-1 of each password, in the order of the alphabet. The window asks the list, always for an answer with made-up lines in it, and hands each answer back as it came. The service compares. So the window never has a whole checksum, and the list never hears which of about two thousand was meant. What it finds counts for that value only: with another password, the line is gone. The window also names those whose line you have ignored, because *none of them* would be wrong.

## Inside: the same as 1Password

**The service decides, and the program that talks to 1Password obeys.** `doma-keys-1password` hears one job at a time (`Job` in `crates/keys/src/one_password.rs`): sign in, list, get these, change this. It never hears of an SSH key, a token or a project that isn't at 1Password. The service connects when Doma Keys opens and hangs up when it closes. Then systemd ends everything of it.

### Through the app

The app of 1Password listens for programs on this computer (`crates/one-password/src/app`). 1Password has published how: [the pieces](https://github.com/1Password/onepassword-ipc-client), [what is in them](https://github.com/1Password/onepassword-sdk-go), and [what the app asks the owner](https://www.1password.dev/sdks/desktop-app-integrations). Nothing of 1Password is a part of Doma.

- **The app looks up which program has connected,** and Linux tells it that only about programs of the same user. So `doma-keys-link` runs as the owner and connects. It hands the connection to the service as an open file, and the service hands it on to `doma-keys-1password`. So what the two say goes past every program of the owner, and also past `doma-keys-link` itself.
- **The app lets one process in,** and not all of Doma. A second `doma-keys-link`, started by somebody else, is another process for 1Password, and it asks the owner. The service talks only to the one that the session has started.
- **Every program can listen in place of the app,** because that place is no file. So before a word is said, the guard looks which file listens. It has to be the 1Password that root has installed, in this system or an earlier one. Otherwise the window names the program, and nothing goes there.
- **A yes ends** after ten minutes without a request, and when 1Password locks. `Asking` says when Doma may bring up the question again. Nobody knows for certain whether the app would let a new connection in without a question, so after an unlock Doma doesn't try. A sign-in counts only if PAM brings it while there is no desktop and nothing is open from before. Everything else counts as an unlock.
- **The list says when an item has changed and not in which version.** So `Known::seen` remembers both for each item. A quiet look is one request, for the vaults and how often each has changed.
- **A change is written into the item as it was read,** with everything in it that Doma doesn't know, and its version goes along. If the phone was faster, the app refuses, and Doma begins with what is there now. So nobody's password is written over.
- **What the app can't show, nobody can check,** such as a passkey. So a change of an item that is there goes only to a login named **Doma test**, until the owner says that it is right (`Changes`).
- **Each answer has an end:** a limit for its length and its time, and what doesn't look as it should is an error. Only the word `itemNotFound` for this very item is a deletion.

### With `op`

**1Password's program for a terminal** needs no app and no click, and signs in as the owner. It is unfree, so it is in no image and in no release of Doma: each computer fetches it from 1Password after the sign-in, in the version of Doma's nixpkgs, and checks it against the checksum there. When the service hangs up, systemd also ends the daemon that `op` leaves behind for a day, and the folder in `/run` where `op` keeps the Secret Key as it is.

- **It asks for the password and the code only where a person types.** So `doma-keys-1password` gives it a terminal that nobody sees (`src/run.rs`), and answers there.
- **Each command has 30 seconds,** and fifty items at once two minutes. `op` itself would wait for ever. It is killed as soon as the service hangs up.
- **What its errors mean** is mostly only in their sentences. A wrong password, a password that was changed since, and a code that is asked for again stop everything until you type something, so nobody tries a wrong password twice.
- **Without a network,** the kernel says when there is another way out (`src/network.rs`), and Doma looks at once.

### One look

Both ways do the same (`crates/one-password/src/look.rs`):

1. The list of all items with their versions. If nothing is new, that was all.
2. The items with another version, and those whose entry has changed here.
3. What is new there comes here, each entry with one write to the disk.
4. What is new here goes there.

It can stop after every step, because of the network, the lock or a power cut. **Nothing has to be remembered for that:** a step makes one entry and one item the same, and what is the same already is left alone.

**What both had last** is a checksum for each field, in the sealed file of the entry. Three values are compared, and no clock is asked who was first: another one there comes here, another one here goes there, and only if both are other ones, their times decide, or 1Password's counts. User name and password always come from the same side, unless one side has only filled in a name that was missing. An echo, an answer that got lost, an old backup and the second computer are nothing special then.

- **Two computers make the same entry of the same item,** because the number of the entry follows from that of the item, and a value from there has the same time on both. So they have nothing to send each other.
- **A login goes there only with something that a phone can use** (`Instead` in `look.rs`). With no more than a passkey, or a password that no site has taken yet, it would be an item with a name and nothing else, and what comes later would be a change that waits for you.
- **A new item carries the number of its entry** in a field named `doma`. If nobody hears that it arrived, the next look finds it by that, and doesn't make it twice. A copy that somebody makes on the phone has the same number in it. So an entry whose item is in the archive or gone only takes one with the same site and user name, and stays deleted otherwise.
- **An item that moves to another vault** gets a new number there. The entry stays the same, with its passkeys and permissions, because everything else of it is equal. It remembers its number from before (`before/…`), so the old half of a move that comes back is something else. An item that moves into a vault that the owner has left out isn't deleted here.
- **The first time only adds and links.** An item belongs to an entry if it has the same number (from an import), the same SSH key, the same site and user name, or exactly the same content. Never by the title alone, and two items are never one entry. A password that somebody has typed here counts if it is later than the item.
- **Only items in the owner's own vaults find an entry like that** (`List::own`, `look/link.rs`): the built-in one, and those that nobody else can write to. Everything else gets an entry of its own, with the name of the vault in the field `shared`. No file of the owner goes away because such an entry has the same key (`Compared`). Otherwise somebody with a shared vault could make a login for `github.com` with the owner's user name, and would get the one-time code, the notes and every later password. A field that is new here never goes into such a vault.
- **Deleted counts only if 1Password says so:** the vault is still there, and there is no such item. An error, an empty account, a vault that isn't shared any more, or another account never deletes anything. A secret that was never at 1Password keeps its entry here (`State::OnlyHere`).
- **Doma remembers that it was the one who archived an item** (`State::PutAway`). Who brings that entry back gets a new item, and the one in the archive isn't shown a second time. If somebody else had put it there before, the click on **Bring back** notes the same (`Common::note_when_back`).
- **Nothing that is deleted gets a new value.** One that is newer than the deletion would bring it back. So an entry that is deleted on its way there only gets notes, and the next look archives its item.
- **One item never stops the others.** The vault says apart whether this one can't be kept or nothing can (`Applied::Refused`). What this Doma can't read, because a newer one has written it, stays as it is (`Here::locked`).
- **Another computer may know more** (`Here::is_behind`). An item without an entry gets one with the time of the item, and that would count more than an older change on a computer that this one hasn't heard of. So old items wait for the repository.
- **An item can only set what is at 1Password, too:** never where an entry was before, whether it asks or signs, or a passkey.
- **`op` can't say *only if nobody was faster*.** So an item is read again right before a change. If the phone gets in between all the same, the user name and the password still belong together afterwards, and the window says that the history of the item has the rest. The app refuses instead.

**`op` never gets JSON for an item that is there.** It would throw away what isn't in there, such as a passkey, without a word. So a change names only the fields that have changed (`password=…`). Every program of a computer can read such arguments, so `crates/one-password/src/hidden.rs` starts `op` in a way that nobody sees them. The first change of an account is one item, which is read again and compared before the next one follows. If anything else in it is different, nothing is written any more until the owner says so.

**When it looks** is in `crates/one-password/src/when.rs`. 1Password tells nobody that something is new, so this is the one thing in Doma that asks again and again, as the owner has wished. It stops while the screen is locked, while nobody is there, and without a network. **Nobody is there** as soon as the picture of the screen saver covers the displays: the session manager says so to logind (`IdleHint`), and the service hears it there, where no program of yours is in between. If 1Password's server doesn't answer although there is a network, Doma tries again every 15 minutes. And where only you can say how it goes on, such as after a no or with a wrong password, it doesn't look again by itself at all.

**In the service,** all of it is one thread in `services/keys/src/one_password.rs`. It takes the lock of the service for one entry at a time and never while something goes over the network, so nothing else waits for 1Password. Closing hangs up first, before the windows hear that it closes.

## What an attacker gets

| Who | Gets | Doesn't get |
| --- | --- | --- |
| **A program that runs as you** | Names of SSH keys, tokens and projects, and what they were used for. For which app and which account a password is saved. Can ask, and gets a pause after three no. Hears on the session bus what apps such as Chromium and `gh` fetch without encryption, and can start Chromium itself. With a false Firefox, up to five guesses an hour for a site whether a login is there | Values, and the list of your logins |
| **A hook below a `git push` that you typed** | One sign-in at that server, in place of yours | Any other server |
| **A program that you typed yourself** | It can turn into `gh`, and read or do everyday work at GitHub as if you had typed that. It is in the log | The token, and everything that asks each time |
| **A program that you allowed to use GitHub once** | What `gh` does every day, for a minute | The token, and everything that asks each time |
| **A program that you allowed** | The use of this key at this server until the permission ends. It can push something else than it said | The key itself, and other servers |
| **A program that got a value** | That value, for good | Anything else |
| **A website** | What you fill in there. A bad script on the right site reads that, too. A passkey says to it that Doma has checked who you are, though it was only a click | Anything without your click, other sites, passkeys |
| **Somebody who has taken over Firefox** | What you fill in, and passkey sign-ins that you click | The rest |
| **`doma-keys-github`, taken over** | The token, once you allow a request | Everything else |
| **`doma-keys-1password`, or `op`, taken over** | Your account at 1Password: everything in it, also to change it | What isn't at 1Password. A wrong password from there is in the window with the one before it |
| **A program that listens in place of the app of 1Password** | Nothing. The window names it | Everything |
| **Another program that asks the real app itself,** also under the name *Doma Keys* | Nothing until you say yes in the question of 1Password, which names the program. Doma's is `doma-keys-link`. Doma leaves `polkitPolicyOwners` of NixOS empty: with a name in there, one yes can count for every program for 15 minutes | Everything, if you say no |
| **A program that has got something into the real app,** such as by starting it itself | Your account at 1Password, which it has anyway, and each new login that you make. **It can also give a login another website.** That comes here without a question, also if the password stays the same, and then that site is offered the password. [The owner wants it so](DECISIONS.md#the-system). Only you can notice it, in the first line of the list in Firefox, and nothing goes without your click there | What isn't at 1Password |
| **Whoever has your account at 1Password** | The same. Deleting everything there waits here for your click, also if it happens bit by bit | |
| **Somebody who shares a vault of 1Password with you** | An entry of their own here, with any name and site. A new password that you type for a login in that vault | Everything else: no item of theirs gets an entry of yours, whatever it looks like. An SSH key of theirs is offered last and asks |
| **Your Git host, or whoever copies the repository** | How many entries there are, when each changes, about how large it is, and the names of your computers. A copy stays forever | Contents. It can't make, change or swap an entry. An older or incomplete set is noticed |
| **A stolen computer that is off** | Nothing with an encrypted disk. **Without one, a short sign-in password is found within hours or days,** and the log lies there as it is: which logins were filled in at which sites in the last half year. Each try takes 64 MB and nearly half a second here, and about as much at the password file of the system, which would be the easier place | |
| **A lost computer that you have removed** | What it knew. It can still write old things into the repository until you take its key away at GitHub | Anything new. Your other computers don't believe it |
| **A computer that runs, with a locked screen** | From its memory: passwords of apps, and what a permission still covers | The rest |
| **Whoever finds the paper** | Everything, if the address is on it or they can read the repository | |
| **Root** | Everything while it is open. That is why [a program needs a click to become root](SECURITY.md#becoming-root) | Entries while it is closed |

`crates/keys`, `crates/vault` and `services/keys` have tests that try these. **A new way that somebody finds goes there.**

## What it doesn't protect from

- **What you allow.** The window says who asks and what for, and can't know what a program does with it.
- **Somebody who writes an attack for Doma itself.** The session and the compositor run as you. Whoever replaces the whole desktop can also show a false window, and one that looks like Doma's can ask for your password.
- **A changed Firefox.** A program can start Firefox with a profile of its own. The first line of the list, *For bank.example*, is what tells you.
- **A changed `~/.bashrc` or `PATH`.** Then another program runs than the one that you typed.
- **What you see and paste.** A shared screen shows what you **Show**, and the window in front can read the clipboard for a minute.
- **An old set for a computer that has just come in.** It can't know better, so its window says before it goes on: *Last changed on 29 December by maple*.
- **The night.** A permission ends after 4 hours, and while the screen is locked nobody can be asked. So a push at night can wait until the morning. The agent gets a clear sentence, and one balloon is there.
- **Old copies in Git's history.** They are sealed with the same key. A password that has leaked has to be changed. Deleting it isn't enough.
- **Losing everything at once:** the computers and the paper. Nobody can help then.

### Known gaps

We know of these, and they are open:

- **A yes for 4 hours reaches further than its window says,** if somebody writes an attack for it. What Claude Code starts is covered, whoever has told it to. [What we tried, and why there is no rule against it](SECURITY.md#a-yes-for-everything-it-starts). **Once**, or **Ask every time** at the entry, leaves no such gap.
- **Always lets every program of yours use that key,** because each can start Claude Code, also over systemd, and tell it what to do. Whoever starts it can look into it, too, and the guard only notices that while it lasts. The window says the first of these before you choose it.
- **A program can turn into a service of Doma and still have another one inside of it.** The portal and the services that Doma trusts prove which connection is their own, so it is no use any more to connect first and to turn into one of them then. But a program can also let another one look into it before that. We have tried it with two programs of our own: the kernel lets the other one stay. So somebody who writes an attack for Doma could have systemd start the real portal, get into it and see the screen and the clipboard, or ask for something in the name of the profile service. Windows aren't affected, because the session starts them itself. Only the kernel's part of the guard could close that, as it does for programs that open [protected files](PROTECTED_FILES.md).
- **A call can begin without a question, if a program says that you have allowed it before.** What you allow for the next time isn't kept by Doma, but where every program without a room can write. The red line around the screen, the icon in the tray and **Stop** are there all the same.
- **The balloon says whether you have a login at a site.** It asks *Save this login?* or *Change this login?*, and every program can read balloons. With a false Firefox it can try five sites in an hour for each of them. One sentence for both would close that.
- **False questions can hide a real one** under **Computers…**. Whoever can write to your repository can put them there, and the window shows eight. The four newest come first, so hundreds that were there before hide nothing. But a program that waits for your new computer to ask, and then writes hundreds at once, still hides it most of the time. The 24 words let a new computer in without a question.
- **A key out of the middle of a text,** such as a note of yours: `doma hit` doesn't know that it was in there. It only counts files that a program keeps its keys in, and those that an entry can go back to.

## At rest

The service takes about 5 MB and never wakes up by itself, unless it keeps 1Password the same. Then it looks there every 2 minutes while you work, which is one short request to its app, or a fifth of a second of `op`. With a locked screen, and without you, nothing of that happens and nothing of it runs. The only timers run after something has happened: 30 seconds after a change, at the end of a permission, and a minute after **Copy**. While a password is tried, it takes 64 MB more for half a second.

## Building and testing

- **Windows and programs** are built against the made-up Doma Keys (`doma_keys::fake`): in a test in memory, or over sockets in the folder that `DOMA_KEYS` names. It asks no guard and writes nothing to the disk. On a virtual screen, `doma-fake keys` is the made-up one, and `doma-fake keys-wish lock` lets something happen in it.
- **A finished build on a virtual screen** finds no Doma Keys, and never the one of the computer that it runs on.
- **The update from oo7** is tried with the real oo7, PAM and message bus in `services/keys/trial/apps.nix`, in the middle of a session and back again. `trial/box` runs Chromium, Signal, VSCodium and `gh` against the Secret Service of Doma Keys, without a network.
- **SSH and Git** are the real ones in `services/keys/tests/ssh.rs`, with somebody who types in a real terminal and servers on this computer. `services/keys/trial/ssh` tries them with the real guard, which runs as root, and with systemd's sockets.
- **The sign-in** is tried with the real PAM, greetd, logind and `passwd` in a small machine that is made in a minute, without root on your computer: `services/keys/trial/try.sh`. `vm-keys` does it with all of Doma, and `vm-keys-trouble` breaks it there. `trial/arrive.sh` tries there that the first sign-in takes in what the setup of a new computer has left.
- **The service** is tried without its sockets in `services/keys/tests`: a folder, a made-up guard, and something that holds files as systemd does.
- **Secrets in memory** are `doma_keys::Secret`: they never print themselves, travel as Base64 so that JSON makes no copies of them, and are wiped.
- **1Password** is made up everywhere: its app and `op`, which does the same as the real one in 74 recorded commands. `apps/keys/tests/real.rs` has the window with the real service in front of it. `services/keys/tests/one_password.rs` has the whole service with the app, also for two computers with one repository on a day with a hundred changes, and with a stop after each step of a look. `services/keys-1password/tests/whole.rs` has it with `op`. **The real `op`** runs without a network in `services/keys/trial/one-password.nix`, in its real unit, and there the real guard also tells a made-up app that root has installed from one that an owner's program has started. `services/keys-1password/examples/try_op.rs` tries it at a made-up server. **A whole day of somebody with 1Password on the phone** is played by `ONLY=app services/keys-firefox/examples/try.sh`, with the real service, window, list and Firefox and 400 items.
- **The add-on** is tried in the real Firefox of nixpkgs, on a virtual screen, with real clicks and made-up sites: `services/keys-firefox/examples/try.sh`, and `room/room.sh` beside it does the same in a room. `ONLY=starts` before the first one ends Firefox and starts it again, also after a crash, with a newer add-on, and with a loader that is broken on purpose. Somebody has to start that, and no check does. `services/keys/src/firefox/tests.rs` says to the service what it would say, and also what it never would.
- **`gh`, Cargo and Git** are the real ones in the tests, with a made-up GitHub, a made-up registry and a made-up server. The build server has no `gh`, so that test says what to do.

**Nobody has tried yet:** a push to the real GitHub out of Doma Keys, a real website, also none with passkeys, a real security key, GitHub with `refs/doma/keys` and a deploy key, a real export of 1Password (ours are made up from its documentation), **a real account at 1Password** (above all whether a real passkey survives a changed password, how long a look takes, the code at the first sign-in, a wrong password, and what it says after too many requests), XX
