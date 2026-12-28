# What apps did to your files

Which app made this file? What did the new app change today? Can I have the text back as it was before? No desktop answers these questions for all files. Doma could.

**This is a plan for later,** after [app isolation](APP_ISOLATION.md), and not for one of the next releases. The owner asked for it on 28 December 2026. Nothing of it is built or tried.

## Is it realistic?

Yes, and without a file system of our own. There are three parts, and each is harder than the one before:

| Question | How | Possible? |
| --- | --- | --- |
| Which app made, changed, renamed or deleted a file, and when? | Linux reports it together with the process, through [`fanotify`](https://www.man7.org/linux/man-pages/man7/fanotify.7.html), and Doma knows which app a process belongs to | Yes |
| What was in it before? | Before an app writes to a file for the first time, Doma keeps a copy. On Btrfs, a copy shares everything that stays the same, so it's quick and needs little space | Yes, for isolated apps |
| The same for every program, also in Terminal | A program with root that listens to the kernel | Mostly. There will be gaps, and it costs speed |

Isolated apps are the easy case. They get to your files only through Doma, so Doma sees each step before it happens.

## What you would see

- **In the properties of a file:** which app made it, and who changed it when, with the version before each change.
- **In the properties of an app:** all files that it made, changed or deleted.
- **Undo for an app:** everything it did to your files today is taken back at once, and what others have changed since is left alone.

## What it can't do

- **It doesn't know why.** If you delete a file in Explorer, the list says Explorer.
- **`fanotify` alone misses some changes.** An app can write to a file through memory (`mmap`), and that isn't reported. If too much happens at once, reports are lost. The list has to say where it has a gap.
- **Some folders are too busy.** Caches and the folders of compilers change thousands of files each minute, so they are left out.
- **It ends at this computer.** A file on a USB drive that was changed elsewhere has no history from there.
- **The list is private itself.** It says what you worked on and when. It stays on this computer, it is encrypted with the disk, and you can delete it or turn it off.

## Why not a file system of our own

It would know everything, but it would also hold all of your files, and a mistake in there loses them. Btrfs has been in use for many years and already has the cheap copies. What is missing is only the list, and that can live beside it.

## The order

1. A list for isolated apps: who, what and when. It is in the properties of the app and of the file.
2. Versions from before each change, and **Undo** for an app.
3. All other programs, if the numbers for speed allow it.
