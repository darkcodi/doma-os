# App isolation

On a phone, an app can't read your photos until you allow it. On a computer, every app you start can read everything that you can. Doma should be closer to the phone.

**None of it is built yet.** On 27 December 2026, the owner agreed to [the sources](#where-apps-come-from) and [the order](#the-order). How the isolation works is [proposed](DECISIONS.md#filled-in-by-these-docs). It builds on the app layer, the first step to [fast changes](FAST_CHANGES.md#1-apps-get-a-layer-of-their-own).

## How it should feel

1. You install an app and open it. It has a home folder of its own, and yours isn't in it.
2. You open a file with **File › Open**. The dialog is Doma's, so the app gets the file that you chose, and nobody asks anything.
3. The app looks into **Pictures** by itself. It has to wait, and Doma asks: may it?
4. Doma remembers the answer. You can change it later, for each app and each folder.

**You have the last word,** as [everywhere in Doma](SECURITY.md#rules). An app can be allowed everything with one click, and nothing asks for a password.

What the question looks like is a choice for the owner, from pictures, before anyone writes code for it.

## What Doma has already

| Part | Where |
| --- | --- |
| A sandbox with [bubblewrap](https://github.com/containers/bubblewrap), so far for agents | `crates/dev/src/sandbox.rs` |
| A name for every running app that the system can check | The scopes that the session manager makes |
| Dialogs for files, and sharing one window | `services/portal` |
| A window that asks the owner | `apps/confirm` |
| A socket of its own for apps in a sandbox, without Doma's private protocols | `compositor/src/thirdparty/sandbox.rs` |

## The question at the first touch

Linux has no finished way to ask at the moment when an app opens a folder. [One was proposed](https://lwn.net/Articles/1012939/) for the kernel in 2025, and as far as we could find on 27 December 2026, it isn't in there.

`fanotify` can do what is needed. It holds an app that opens a file or a folder until another program has answered:

1. The app sees your personal folders, but read-only.
2. A small helper watches these folders, as this one app sees them. It needs root for that.
3. The first time the app opens something in there, it waits. Doma asks you.
4. After a yes, the folder is opened for writing and no longer watched, so it costs nothing from then on. After a no, the app gets an error, as with any file it may not read.

Why read-only at first: `fanotify` doesn't report when a file is deleted or renamed, so an app could do that without a question.

**Nobody has tried this yet.** The prototype has to answer how apps behave while they wait, what they do after a no, and whether an app can learn the names of files without opening them.

## What it can't do

- **Terminal and code editors need everything.** A shell that can't read your files is of no use.
- **Some apps look for files by themselves.** A project in Blender or Kdenlive names its pictures and films, and the file dialog knows nothing of them. So there will be questions.
- **X11 apps share one X server** and can watch each other there. They would need one for each app.
- **It doesn't make an app honest.** What you allow, it can send away.

## Where apps come from

| Source | Used | Why |
| --- | --- | --- |
| nixpkgs | First, as today | Built and signed by one project, and pinned by `flake.lock` |
| [Flathub](https://flathub.org/) | Second | Many makers publish there themselves, and every app says what it needs |
| A downloaded AppImage, `.deb` or `.rpm` | Third, always isolated | Some apps are nowhere else. Doma unpacks them and never runs their install scripts |
| The [AUR](https://aur.archlinux.org/) | No | Build scripts by anybody, which nobody reviews. Nami [tried the 275 most used](https://namios.dev/docs/nami/aur), and 38 couldn't be built |
| Homebrew | No | Its apps with windows are for the Mac |

Everything is pinned by a hash, so that two computers get the same. But a hash doesn't bring back a file that its maker has deleted. For downloads, Doma should be able to keep a copy.

**Flathub alone isn't enough.** This is what its 100 most popular apps were allowed on 27 December 2026:

| They may | Apps |
| --- | --- |
| Read and write all of your files | 36 |
| Read all of your files | 6 |
| Use some of your folders | 32 |
| Use none of your folders | 26 |
| Start programs outside of their sandbox, counted separately | 14 |

These lists are still a good start: they say whether an app needs the network, sound or other devices. Doma can use them for the same apps from nixpkgs.

## The order

1. **A prototype of the question,** with a browser, GIMP and a game.
2. **Downloads and Flathub,** isolated from the first day.
3. **Apps from nixpkgs,** once the question has proved itself.
