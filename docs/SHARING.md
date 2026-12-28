# Sharing

How a working setup gets from one person to another: open it, try it, keep your own version, use it, share it on. [Security](SECURITY.md#what-each-step-can-reach) says what each step can reach.

## Two choices

What you run is always a pair: a Doma build and a system profile. **System Properties** shows both, with their running revisions, and lets you change one without the other: the build under **Updates**, and the profile under **Advanced**.

| Source | You can give it |
| --- | --- |
| Doma build | One of [five sources](#where-doma-comes-from) |
| System profile | A single TOML file, a folder, a bundle, a Git repository, or an HTTPS link to a bundle, repository or entry file |

### Where Doma comes from

**Change…** under **Where Doma comes from** offers these:

| Choice | What you get | What Doma Update offers later |
| --- | --- | --- |
| **Official releases** | The newest finished version | The next one |
| **Official, main branch** | What is being worked on, or another branch | What was added to the branch |
| **Fork releases** | The newest finished version of a fork | The next one of the same fork |
| **Fork, main branch** | The same for a fork, or another branch of it | What was added to the branch |
| **Folder** | Doma's source on this computer, including uncommitted edits | Nothing |

- **A fork is named as `owner/name`,** or by the address of its repository on any Git host.
- **Choosing installs nothing.** Doma prepares the new version, and **Activate** puts it in place. The version before it stays in [History](DESIGN.md#history).
- **Other versions…** goes to a certain release or commit. A commit stays as it is: nothing newer is offered until you choose a branch or the releases again.
- **Versions for testers,** such as `1.1-rc1`, come only to people who already have one, or if there is no finished version at all.
- **Your packages follow.** [flake.lock](ARCHITECTURE.md#versions-before-a-build) then names the commit you chose and the packages it was made with. If yours are newer, they stay.

A profile remembers which build it was made with. When you open someone's profile, you can try it on your current build or boot the author's exact pairing.

## From someone else's setup to your own

### 1. Open

Open a file, drop a folder or paste a URL. Doma reads `doma.toml` at the root unless you name another entry point, and refuses a profile with [missing or escaping inputs](PROFILES.md#imports-and-assets). Opening never installs or runs anything. If the profile holds [several computers](PROFILES.md#several-computers), Doma asks which one you want.

Doma checks the profile against the schema of the build it was made with. That schema is a data file, so a friend's fork or a newer release can be opened without running it. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

### 2. Try

**Only try something from someone you trust.** Trying is how you say that you do. Nothing asks you a second time.

Doma shows how the setup differs from yours. **Try** then boots it in a virtual machine next to your own desktop, in a window with a plum title that says **Preview**. Inside, Control Panel and Software work as usual, so you can change whatever you like.

A preview works like a real desktop. It has your internet connection, network, graphics card, sound, camera, USB devices and clipboard. It can also read a copy of the files you [included without encryption](PROFILES.md#files-in-your-repository). The originals never change.

Closing the preview discards everything you didn't save. If you made or changed files in it, Doma lists them first, so that you can take them with you. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

How long a preview takes to start depends on the build. Whatever has [finished programs](ARCHITECTURE.md#finished-programs) needs little more than downloads. Anything else has to be compiled first, such as most forks. Your first preview also downloads the virtual machine, about 115 MB.

### 3. Save Profile As…

This saves a copy of the profile to your computer, with the changes you made in the preview and a reference to where it came from. You can commit the copy and push it to a repository of your choice. Nothing is pushed or activated for you.

### 4. Use on This Machine

This makes the setup your own. It starts with a review, and activates the snapshot you previewed, even if the author has changed theirs since. Any Doma build will do, a fork included. Your hardware settings, disks, identities, secrets and files stay as they are, and your current system remains bootable.

Your profile repository stays yours. The new profile arrives in it as one change that you can commit or undo. Your own folders to keep are carried over and the author's are added, so none of your files disappear. If you have several computers, you choose which of them get it. If the author sent files along, they go into your home folder and are kept. They never replace one of yours. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

### 5. Share

What you share is a repository of files. It holds your setup, which is your apps, services, shortcuts and settings, and every file you [included without encryption](PROFILES.md#files-in-your-repository). If you have [several computers](PROFILES.md#several-computers), it is the setup of the one you are at, put together into a single profile. The names of your computers stay behind.

Choose how to hand it over:

| Form | Good for | Keep in mind |
| --- | --- | --- |
| Git repository | Most cases. You send its link, or put it on a web page | Goes to your [public repository](DECISIONS.md#where-published-profiles-live), on the Git host of your choice |
| Folder or bundle | Copying to a USB drive, or sending it yourself | A bundle is the whole repository in a single file. Any size will do |
| [Bootable image](INSTALLER.md) | Trying or installing without a network | Any size that fits on the drive |
| Single `doma.toml` | Pasting into a chat | The setup alone, with every imported part merged in. It can't carry files, not even a wallpaper |

Doma shows everything that goes along before it leaves your computer. It also names what the setup needs and can't bring, such as a piece of hardware.

**Doma warns, and you decide.** The review points out:

- files over 10 MB on their way to a Git host. Every host has its own limits, and keeping to them is up to you
- files that usually hold keys or passwords, such as a `.env` file or an SSH key
- a wallpaper from your own pictures, such as a family photo

**What stays behind:** all other files, [secrets](SECURITY.md#secrets), sessions, hardware settings and Git history.

**Other files, just this once.** You can add any other file to a single bundle or image in the review, SSH keys and sign-ins included. It doesn't go into your repository. Doma encrypts them with a passphrase you choose, unless you turn that off.

(The last two warnings and the part about other files are [proposed](DECISIONS.md#filled-in-by-these-docs).)

## Moving to a new computer

To take everything from one laptop to the next, build a [bootable image](INSTALLER.md) and add all your files in the review. Write it to a USB drive, and install the new laptop from it.

Under **Other files…**, press **Add** in your home folder without choosing anything. That means all your files: what [survives a restart](PROFILES.md#what-is-kept-without-an-entry), with settings such as `~/.bashrc`. The cache stays behind, a link goes along as a link, and the review names what Doma may not read. Other files have to be the ones you reviewed. A whole home folder goes along as it is when it is written, because programs change something in it all the time. ([Proposed](DECISIONS.md#filled-in-by-these-docs))

You get your setup, files, keys and sign-ins. Your profile repository comes along too, with its secrets and history, and the old laptop or your recovery key [opens the secrets](SECURITY.md#secrets). Only temporary files and what belongs to the old computer stay behind, such as its display layout and host keys. In the installer, the new laptop can take the old one's place or join your other computers.

If the old laptop is gone, your [profile repository](INSTALLER.md#installing) and your backups bring everything back.

## Links

**Copy Link** gives you a link to exactly the version you shared. Change your setup tomorrow and the link still opens the version you sent.

Your own profile repository is private, so a link into it would open for nobody else. Shared versions therefore go to a [second, public repository](DECISIONS.md#where-published-profiles-live), which holds only what you reviewed. It can be on GitHub, GitLab, Codeberg or any other Git host.

Changes you haven't published can't be linked. Doma offers to send a bundle, or to publish the snapshot you just reviewed and then copy the link.

## Staying up to date with someone

A profile you opened stays at the revision you opened. Following its author is opt-in. Each new version then goes through the same review as the first.
