# Performance

Doma has to feel instant, and cost next to nothing while you aren't doing anything. That is a requirement with numbers. A change that breaks one of them is a bug.

## Budgets

These hold on both of the [first computers](DECISIONS.md#the-first-computers) with a release build: a fast PC with a very large display, and a laptop from 2016. The numbers are [proposed](DECISIONS.md#filled-in-by-these-docs). [Status](STATUS.md) has what was measured so far.

| What | Budget |
| --- | --- |
| Nothing changes on screen | No frame is drawn, and no part of Doma wakes up by itself. The whole desktop uses less than 0.1% of one CPU core |
| Something small changes, such as the clock or a progress bar | Less than 1% of one core. The cost follows the size of the change, not the size of the screen |
| Scrolling, dragging, resizing | Every frame is ready in time: within 8.3 ms on the PC at 120 Hz, and within 16.7 ms on the laptop at 60 Hz. Doma uses at most half of that |
| A key or a click | Shows in the next frame, or the one after |
| Opening one of Doma's apps again | 100 ms until its window has content |
| Installing an app whose files are on the disk already | 3 seconds from the click on **Install** until it can be opened |
| Memory the compositor keeps for itself | 50 MiB with one display |
| Memory one of Doma's apps keeps for itself | 20 MiB at rest |
| All of Doma's own programs after sign-in | 200 MiB |
| The whole system after sign-in, with no window open | 500 MiB on the laptop, including the kernel, drivers and services |
| Working out a change with Nix | Up to 1 GiB for a few seconds, then it is free again |
| Over days | Memory, threads and open files don't grow |

Memory that a program keeps for itself leaves out what it shares with others, such as libraries and fonts. It also leaves out the pictures of its windows. At 1920 × 1080, one full-screen picture takes 8 MiB. At 5120 × 2160, the size of the PC's display, it takes 42 MiB. A window usually needs two. The whole system is measured as total memory minus available memory, five minutes after sign-in.

For the whole system, a [comparison from October 2026](https://computingforgeeks.com/desktop-environment-ram-usage/) measured Ubuntu at 745 MiB with LXQt, the lightest desktop in it, and at 888 MiB with Xfce. Without any desktop, Ubuntu already took 427 MiB. A plain NixOS server [starts at 288 MB](https://lowendspirit.com/discussion/11543/shrinking-nixos-ram-footprint-and-resource-requirements-to-the-bare-minimum).

## Rules that keep it that way

1. **Nothing changed, nothing done.** Every part sleeps until an event wakes it. Nothing looks for changes on a timer.
2. **Draw only what changed.** A blinking cursor redraws the cursor, not the window.
3. **A window never waits.** Anything slow runs beside the interface and shows how far it has got.
4. **Work is done once.** Icons, text layouts and thumbnails are kept for as long as what they were made from stays the same.
5. **Memory goes back.** A window that has been out of sight for a while returns its pictures. A closed app is gone. Services that are rarely needed start on demand.

## Watching without waking up

Some parts of Doma look at what other programs, the clock or the computer do. None of that may cost anything at rest.

**The watcher** notices [apps that are stuck](DESIGN.md#when-something-is-stuck). It gives every process of every app a timer of the kernel's that counts only the time on a processor. The kernel also says when a program starts, and when programs have to wait for memory. Measured in a virtual machine with systemd, beside 50 apps at rest and one that draws a little all the time:

| What | Cost |
| --- | --- |
| 60 seconds at rest | 0 wakeups, 0.000 ms of a processor |
| Its memory | 7 MB, of which 0.7 MB are its own |
| Programs that start | One look at the groups of apps, half a minute after the first. More starts in between cost nothing |
| An app that has had a processor for a minute, and at least a quarter of one all that time | A closer look every 15 seconds, for about half a minute. After that, it is trusted for ten minutes of processor time |
| Something stuck | One look a minute, until it isn't |

**Task Manager** reads everything once a second, but only while somebody can see it. A minimized window and one behind a locked screen read nothing, and the case `tasks.end` counts 0 frames and 0 wakeups for it.

**The daily look for [known holes](DESIGN.md#known-holes)** starts once a day by a timer of systemd, at the lowest priority for the processor and the disk, and ends. Through 40 projects and 146,000 files it took 1.4 seconds on the PC on 30 December 2026, with a program that wasn't optimized. The list is fetched only when it has changed, and then it is 700 kB.

**While nobody is there,** the lock screen wakes up once a minute, when the clock goes on, and makes the picture anew: about 50 ms of a processor at 1920 × 1080, on a thread of its own. Once the displays are off, it doesn't wake up at all. Photos that change faster than once a minute need a timer of their own, also only while the displays are on. In Display Properties, the small monitor is drawn once and kept. The case `lock.at-rest` counts.

**Batteries** are never looked at by a timer. UPower says when something is new, and the session manager and the taskbar listen. There is one timer, for the minute before an empty battery puts the computer to sleep, and one for the seconds in the message about it. The cases `taskbar.battery-at-rest` and `settings.display-at-rest` count 0 frames and 0 wakeups.

Whether an app still answers is only asked after a click or a key: one short message, one answer, and a timer that is taken back.

## When there isn't enough for all

[Architecture](ARCHITECTURE.md#who-goes-first) says who goes first. The numbers behind it are from 27 December 2026. They come from stand-ins, on two cores with four threads of a PC, like the laptop: a desktop and an app that need a picture 60 times a second, a video that needs 4 ms of a processor for each of its pictures, and builds with 8 or 24 busy threads. Other builds ran on the same computer. The range has all three runs of 4 seconds.

| Beside it | All apps alike: app late | Video late | As it is now: app late | Video late |
| --- | ---: | ---: | ---: | ---: |
| A hidden build with 8 threads | 4–18% | 10–45% | 0% | 0% |
| A hidden build with 24 threads | 11–34% | 77–100% | 0% | 0% |
| A build in the tab that shows, and a hidden one | 8–63% | 63–100% | 0% | 0% |
| A hidden build, and the app in front is busy with 8 threads itself | 18–39% | 93–100% | 2–18% | 1–8% |

The desktop's own pictures were never late in any of them. Nobody waits for the last picture of the app in a run, so that one isn't counted.

**Why seen windows have nearly as much as the one in front.** With 1000 for the app in front and 300 for the others, the video was late in 98 to 100% of its pictures as soon as the app in front was busy itself. With 1000 and 800, that was 0 to 54%, and the app in front lost nothing. A build in a tab that shows must have less than a window, or the video beside it is late in up to 25%.

**Memory,** in a virtual machine with 1.4 GB: an app takes more than there is, while a part of the desktop and another app rest with 28 MB each. Of the desktop, 0 KB were compressed, and of the app 9 to 18 MB. The softer kind of protection (`MemoryLow`) didn't help: 27 of the 28 MB were gone. Until then it had only been tried with a limit for a group, where the kernel does it in another way.

**When memory had run out,** the kernel ended the program that took it all, although a part of the desktop held 300 MB. The rest of that app went on.

| What it costs at rest | |
| --- | --- |
| The watcher, 60 seconds beside 51 apps | 0 wakeups |
| The whole desktop with four windows, 60 seconds (`session.at-rest`) | 0 wakeups, 0 frames |
| Another window comes to the front | One message to systemd for each app whose place changes |
| 41 changes within 0.2 seconds | 71 wakeups of the watcher in all |

## The expensive neighbor

Doma has one cost that other desktops don't: Nix. At rest it costs next to nothing, because its service starts on demand. But when you turn on a service or update the system, Nix first works out what to build. In [one measurement](https://discourse.nixos.org/t/nix-eats-more-than-1-5-gib-ram-during-updates/79052/5), that took 4.6 seconds and over 800 MiB for a system with GNOME, four times the budget for all of Doma's own programs. For Doma itself, it was [about 10 seconds of processor time](FAST_CHANGES.md#what-is-slow) on 27 December 2026. [Fast changes](FAST_CHANGES.md) is the plan to avoid that, and apps have come first. Meanwhile, Nix is kept at a distance:

- **Most clicks never reach it.** Settings that need no build are [read from the profile](ARCHITECTURE.md#what-goes-through-a-build).
- **An app needs only a small part of it,** see [below](#what-an-app-costs).
- **A build runs in the background,** with the lowest priority and a memory limit. The desktop keeps its budgets meanwhile.
- **Changes share a build.** Turn on three services in a row, and they are built together.
- **Nothing is worked out twice.** Doma remembers which system a snapshot leads to, so [History](DESIGN.md#history) reaches a version that is still on the disk without asking Nix. The activation helper makes its own check while the build runs, so **Activate** doesn't have to wait for it.
- **The memory is back within seconds.** Nix normally [holds on to it](https://github.com/NixOS/nix/issues/5200) until every download and build has finished. Doma works out a change in a program of its own, which ends before the building starts.

### What an app costs

Nix works out the [set of apps](ARCHITECTURE.md#the-app-layer) and not the system. These are seconds of a processor, measured on 27 December 2026:

| What | Processor time |
| --- | --- |
| A set with 7 apps, worked out from nothing | 3.1 to 3.7 s |
| A set with 20 apps, worked out from nothing | 3.5 s |
| One more app | 1.0 to 1.6 s |

- **What the present set says isn't worked out again.** It has a list of what each of its apps consists of, and the next set takes that over. This is where most of the time goes away.
- **Somebody waits for it.** So working out a set has the priority of any other program, and not that of a build. The memory limit is the same.
- **Many at once are worked out hardly more than once each.** An app whose turn it is takes along those that have arrived meanwhile.
- **Before the link moves, everything has to be on the disk.** Sets that are ready at the same time wait for that together. On a virtual screen, where a stand-in replaces Nix, the way from the click to the window took 0.1 seconds. While others compiled on the same computer, it took 1 to 2, and most of that was the wait for the disk.

The whole way from the click was measured in a virtual machine with 2 processors, while others compiled on the same computer. The app was a terminal, with its files on the disk already in place of a download:

| When | Until it was installed | Until its window was there |
| --- | --- | --- |
| Version 0.2.1, at rest, with one more click on **Activate** | 30.9 s | About 33 s |
| Version 0.2.1, on a busy computer | 42 to 82 s | |
| The first app, 18 seconds after the start, in four runs | 5.3 to 12.3 s | 6.9 to 13.9 s |
| One more beside 19 others, 18 seconds after the start, in two runs | 5.5 to 6.9 s | 7.2 to 8.7 s |
| One more beside 18 others, once Nix has been used since the start | 4.4 s | 5.9 s |

- **So it is still above the budget.** The number of apps hardly matters.
- **Right after a start, reading takes the longest.** In a run with 5.6 seconds until the first app was installed, 4.5 went into working out the set, and only 1.1 of them were a processor. The rest was reading nixpkgs from the disk for the first time.
- **Later, building the set does.** With 19 apps, putting the links, icons and file types together took 2.0 of the 4.4 seconds, and working out the set 1.4.
- **The test is a part of these times.** Opening the Start menu and the app takes it about 1.6 seconds.
- **19 apps at once,** from one edit by hand, took 57 to 68 seconds.

`vm-switch` still says how long the first app takes. The other rows are from a longer test, which nothing repeats. Nobody has measured any of it on a real computer.

## What a room costs

An app from outside Doma runs [in a room](APP_ISOLATION_DESIGN.md), and what it reads and sends goes through Doma. These numbers were taken by hand on the owner's PC, on 29 December 2026:

| What | Without a room | In a room |
| --- | --- | --- |
| Until the program of an app runs | | About 67 ms later |
| Writing 1 GB into a folder of yours | 0.63 s | 1.4 s |
| Reading it again from memory | 0.09 s | 0.14 s |
| `find` over 20,000 files | 13 ms | 151 ms |
| `git status` | 32 ms | 174 ms |
| 1,000 programs, one after the other | 0.72 s | 0.85 s |
| Internet | | 8 to 13 Gbit/s, and less than 0.1 ms more for a new connection |

- **Only your folders cost that.** The app's own settings and caches are ordinary files for it.
- **At rest, nothing wakes up.** A question that waits for you is one timer. The permission service ends 10 seconds after the last app in a room.
- **The window of GIMP came 0.2 to 0.4 seconds later** than without a room. That was only two runs on a very busy computer.
- **Nobody has measured** how much memory a room takes, how all of this is on the laptop, and how a large project feels in a code editor.

## What the VM costs

**Open in VM** starts [a small machine](APP_ISOLATION_DESIGN.md#the-vm). These are the best times on the owner's PC, on 29 December 2026, while others compiled on it. The processor draws, because the machine has no graphics card.

| What | Time | Memory |
| --- | --- | --- |
| Until the app starts | 0.57 s, and 1.1 s when the computer was very busy | |
| Until the window of a terminal | 1.5 s | 272 MB |
| Until the window of galculator, a small app | 2.4 s | |
| Until the window of Vial, a large AppImage | 12 s | 581 MB |

The internet is as fast in there as outside. Nothing of the machine runs while no app is open in it, and it takes about 92 MB on the disk.

## How it is measured

- **Counts decide in the check.** Frames, wakeups and memory on a virtual screen hardly vary between runs. A change that raises them fails its check. On a virtual screen nobody else is there, though, and nothing counts on a whole system.
- **Times decide on real hardware.** Frame times, input delay, start-up time and power depend on the computer. They are measured on both of the first ones before every release.
- **Before and after.** A change that is meant to make something faster has both numbers in its commit message, for the same case.

This shows what each program on a virtual screen costs:

```sh
doma screen stats files-test --for 10s
```

For programs that draw meanwhile, it also says how much processor time their longest frame took (`longest-frame-ms`), with everything since the frame before, what 99 of 100 frames stayed within (`p99-frame-ms`) and how long one had to wait for a processor (`longest-wait-ms`).

[Acceptance tests](TESTING.md#acceptance-tests) 24 to 26 cover rest, load and long use. Raising a budget is a decision that a person makes.

## Not known yet

These get a budget with their first measurement.

| What | Measured from |
| --- | --- |
| From sign-in to a usable desktop | M4 |
| From **Install** to an app that is open, on a real computer | M11 |
| From a click on a service to **Activate** | M5 |
| Battery life, at rest and while playing a video | M7 |
| The size of a bootable image | M8 |
