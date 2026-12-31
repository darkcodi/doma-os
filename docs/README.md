# Doma OS docs

Doma OS is being built. These docs describe it in the present tense, also the parts that don't work yet. [Status](STATUS.md) says what does.

**The owner has approved [the design](../design/README.md).** People and coding agents alike build what it shows.

## Start here

| You want to | Read |
| --- | --- |
| Know why Doma exists and who it is for | [Vision](VISION.md) |
| See how it looks and what its apps do | [Design](DESIGN.md) |
| Read and answer Gmail from separate accounts | [Mail](DESIGN.md#mail) |
| Build Rust projects on a faster PC and see where the time went | [Build server](DEVELOPMENT.md#building-rust-on-another-computer), [Build Monitor](DESIGN.md#build-monitor) |
| Know what works today, and what is missing | [Status](STATUS.md) |
| Know what gets built, and in what order | [Roadmap](ROADMAP.md) |
| See what has been decided, and why | [Decisions](DECISIONS.md) |
| Look up a word | [Glossary](GLOSSARY.md) |

## How Doma works

| Page | Covers |
| --- | --- |
| [Architecture](ARCHITECTURE.md) | The pieces, what happens when you change a setting, what must hold when something fails |
| [Profiles](PROFILES.md) | The file format, what a profile holds, folders to keep, snapshots |
| [Installer](INSTALLER.md) | Bootable images, the live desktop and installation |
| [Security](SECURITY.md) | What each step can reach, what could go wrong and what prevents it |
| [Doma Keys](DOMA_KEYS.md) | Passwords, SSH keys and tokens: what you get, and how it works inside |
| [App isolation](APP_ISOLATION.md) | Apps that ask before they get what is yours, what you can rely on, and where apps come from |
| [App isolation inside](APP_ISOLATION_DESIGN.md) | How that works, part by part, and what was left out |
| [App isolation: the options](APP_ISOLATION_OPTIONS.md) | Every window that was shown, also those that weren't chosen, and what other systems do |
| [Protected files](PROTECTED_FILES.md) | Which files only some programs may open, what happens when another one tries, and how it works inside |
| [Security options](SECURITY_OPTIONS.md) | The twelve pieces of security in 0.3.0, with pictures: what each is good for, what speaks against it, and what turned out differently |
| [Performance](PERFORMANCE.md) | Budgets for CPU, memory and speed, and how they are kept |

## How Doma gets built

| Page | Covers |
| --- | --- |
| [Development](DEVELOPMENT.md) | The loop from a failing case to a verified commit, for people and coding agents |
| [Testing](TESTING.md) | Virtual screens, choosing a test, replays and the acceptance tests |
| [Token efficiency](TOKENS_EFFICIENCY.md) | How coding agents get a lot done with few tokens |
| [Contributing](CONTRIBUTING.md) | What helps right now and how to change these docs |

## What is planned

| Page | Covers |
| --- | --- |
| [Fast changes](FAST_CHANGES.md) | Four steps to apps, services and settings that need no build, and whether Doma still needs NixOS after that. The first one is built |
| [What apps did to your files](FILE_HISTORY.md) | A plan for later: which app made, changed or deleted a file, and how to undo it |
| [Pure Rust](PURE_RUST.md) | A plan for later: building Doma with nothing but rustup, and programs that use no C library |

## How to read them

- **Each fact has one home.** The other pages link to it.
- **Proposed** marks something these docs filled in that nobody has agreed to yet. [Decisions](DECISIONS.md) lists every proposal and every open question.
