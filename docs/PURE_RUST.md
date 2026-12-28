# Pure Rust

Doma's own code is all Rust. Some of the libraries it uses are C, and so are some of the tools that build it. One day, Doma should do without them.

**This is a plan for later,** and not for one of the next releases. The owner asked for it on 28 December 2026: "get rid of all C and have pure Rust everywhere", and ideally, only rustup is needed to build this repository. That goal is decided. Everything else here is a proposal: which crate replaces what, the order, and what stays C. Nothing of it is built, and nobody has tried any of these crates in Doma.

## Two goals

| Goal | What it means | Reached when |
| --- | --- | --- |
| **Building** | Rustup is enough to build Doma's programs: no C compiler, no linker from GCC, no `pkg-config`, no libclang, no CMake and no header files | `cargo build --workspace --locked` works in a container that has rustup and no other tool for building |
| **Running** | Doma's programs use no C library | No finished program links to one, and none opens one later, except for [Mesa and what goes with it](#what-stays-c) |

The first can be reached long before the second. A program can also open a C library when it starts, instead of being linked to it. Then building doesn't need the library any more, but running still does.

## Where C is today

There is no C file in this repository. All of it comes from outside. The first two rows matter only for building, the last one only for running, and the others for both.

| What is C | What Doma needs it for | What could replace it | What is in the way |
| --- | --- | --- | --- |
| GCC as the linker, with the files of glibc for it | Putting every program together | [cargo-portable](https://github.com/messense/cargo-portable), a Rust program. It starts [the linker that rustup brings](https://doc.rust-lang.org/rustc/codegen-options/index.html#linker-features) and makes the files for glibc by itself | Its first version is from 14 December 2026. By its docs, build scripts and macros still use the linker of the computer. On NixOS, it has to be told where glibc is |
| Two C files in [Smithay's build script](https://github.com/Smithay/smithay/blob/907cdaa774f9d7d62a2767a4de98bd4c6780df12/build.rs) | Finding out what the installed `libgbm` can do | Two features of Smithay that say it beforehand | Nothing that we know of |
| [AWS-LC](https://github.com/aws/aws-lc-rs) | Encryption for HTTPS, in `crates/download`, `crates/snapshot` and `crates/updates` | [Graviola](https://github.com/ctz/graviola) | It calls itself very new, and we found no independent audit. It needs instructions that most processors have only had since about 2014 |
| `libxkbcommon` | Turning keys into letters, in the compositor and every app, and the pictures of keyboards | [kbvm](https://github.com/mahkoh/kbvm), which the compositor [Jay](https://github.com/mahkoh/jay) uses | Without the C library, [smithay-client-toolkit](https://github.com/Smithay/client-toolkit) has no keyboard, so the apps need one of Doma's own. Smithay can't be built without it at all |
| `libpipewire` | Sharing a window or a display with other apps, in `services/portal` | A small client of Doma's own. [pipewire-native](https://gitlab.freedesktop.org/pipewire/pipewire-native-rs) can't send video yet, and it opens C plugins of PipeWire when it runs | PipeWire doesn't promise that all of its protocol stays the same, so each new version needs a test |
| `libpam` | Checking the password at the lock screen | Asking [`unix_chkpwd`](https://github.com/linux-pam/linux-pam/blob/master/modules/pam_unix/unix_chkpwd.c), a program of the system | [Its manual](https://github.com/linux-pam/linux-pam/blob/master/modules/pam_unix/unix_chkpwd.8.xml) says that apps shouldn't call it, because how that works belongs to PAM alone. The pause after a wrong password would have to come from Doma. It knows only passwords, and no fingerprint readers or security keys |
| `libdisplay-info` | Reading the maker, model and serial number of a display | A reader of Doma's own, with the same [list of makers](https://github.com/vcrhonek/hwdata) | Each name has to stay the same letter by letter, or displays lose their places in the profile |
| `libseat` | Getting the graphics card and the input devices, and changing consoles | Asking [logind](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html) over D-Bus | The compositor's tests run in a small virtual machine without logind. The one for services has it |
| `pixman` | Drawing the desktop without a graphics card, as on every virtual screen | A renderer of Doma's own, for the little that the compositor needs | Speed. It has to be measured against the [budgets](PERFORMANCE.md#budgets) |
| `libudev` | Finding graphics cards and input devices | Code of Doma's own. `crates/hardware` already reads the same notes | `libinput` uses it, too, so it is loaded until that is gone |
| `libgbm`, a part of Mesa | Memory on the graphics card for what is drawn | First, open it only when the compositor starts. Later [dmabuf-allocator](https://github.com/mahkoh/dmabuf-allocator), which Jay uses | Smithay is made for `libgbm`, and the first version of the crate is from 25 November 2026 |
| `libinput` | Keyboards, mice, touchpads, pens and the lid | First, open it only when the compositor starts. Later code of Doma's own | [Touchpads](#the-hardest-piece) |
| glibc and `libgcc_s` | Rust's standard library is built on them | Nothing yet | [Rust itself](#the-steps) has to change |

*Checked on 28 December 2026. Look again before a step begins.*

**Some names only look like C.** `ring`, `rav1d` and `wayland-backend` are in `Cargo.lock` and could compile C, but the way Doma uses them, they don't.

**A part is free already.** By `Cargo.lock`, 33 of the 79 packages need no C besides the linker, such as `doma-profile` and `doma-session-manager`. For 10 more, among them the command `doma` and the profile service, only AWS-LC is in the way.

## The steps

The cheap ones come first. Only the second is early for another reason: without it, nothing builds in a container that has only rustup, and no later step can be tried there.

1. **Nothing new gets in.** A test beside [`only_rust.rs`](../crates/fakes/tests/only_rust.rs) reads `Cargo.lock` and has a list of the crates that bring C. A new one fails, and one that is gone has to leave the list. C files are refused, too. Smithay's two features are turned on, and the one test of `doma dev` that starts a real C compiler gets a made-up one.

   **Done when** the test fails for a crate with C that somebody adds, and Smithay's build script starts no C compiler.
2. **Linking without GCC.** First try cargo-portable in a container that has only rustup, above all with build scripts and macros. If it doesn't fit, write a small program of Doma's own. Either one has to be there first, so one command may come before the first `cargo build`.

   **Done when** the 33 packages build in there.
3. **HTTPS.** First `crates/download`, because it knows the checksum of every file beforehand. Then the other two, where only HTTPS says that something is genuine. The C compiler is needed until all three have changed, and for the portal until step 5, because the bindings of PipeWire compile C, too. They also need libclang.

   **Done when** `cargo tree` finds no `aws-lc-sys`, and a new test sees that wrong certificates are refused: expired, for another name, or from a stranger.
4. **The keyboard in the apps.** First `crates/layouts`, which has tests for the layouts, then the toolkit. Doma also has to say where the layouts and the tables for dead keys are, because today only `libxkbcommon` knows.

   **Done when** no app links to `libxkbcommon`, both libraries gave the same keys for every layout, and tests type a dead key, AltGr and a key that repeats.
5. **Sharing a window, and the password.**

   **Done when** the portal passes its tests with the real PipeWire and without `libpipewire`, and `doma-check-password` tells right from wrong without `libpam`.
6. **The compositor, as far as Doma can do it alone:** `libdisplay-info`, `libseat`, `pixman`, and `libudev` in Doma's own code. One at a time. Today, `libinput` finds keyboards and mice through `libudev`. Doma would have to find them itself, also those that are plugged in later, and hand each one to `libinput`.

   **Done when** `cargo tree` finds none of the four, displays have the names they had, and drawing isn't slower than before.
7. **What depends on Smithay.** First comes the question to its makers whether the keyboard could work without `libxkbcommon`. If not, a small crate of Doma's own could take its place. A copy of Smithay is the last choice. `libgbm` and `libinput` are opened when the compositor starts. Their bindings, `gbm-sys` and `input-sys`, can't do that, so Doma would need its own versions of these two small crates.

   **Done when** the whole repository builds in the container. **That is the first goal.**
8. **`libgbm` and `libinput` for good.**

   **Done when** the compositor opens nothing but the graphics drivers and libglvnd, and recordings from real touchpads lead to the same clicks, scrolling and gestures as before.
9. **glibc.** This isn't in Doma's hands. Rust needs a standard library that talks to the kernel directly, in the version that rustup installs for everybody. Today, [that target](https://doc.rust-lang.org/rustc/platform-support/x86_64-unknown-linux-none.html) has none, and [Eyra](https://github.com/sunfishcode/eyra), which tries it, needs the nightly version. musl is no way out, because it is C as well.

   **Done when** the finished programs link to no library. **That is the second goal,** with the compositor as the exception, because Mesa needs glibc.

## The hardest piece

Touchpads. In `libinput` 1.31.3, they alone take more than 10,000 lines of C, and 52 files have exceptions for certain hardware. Palms, thumbs and jumps differ from laptop to laptop, and only real ones show it. A touchpad that is slightly wrong spoils the whole desktop.

So `libinput` stays until everything before it is done. Doma's own code would first run behind a switch, and become the default only after the owner has used it on real laptops.

## What stays C

- **The system beneath:** the Linux kernel, systemd, NixOS, and the apps that others made.
- **Mesa,** which draws with the graphics card. We found no complete driver in Rust. The compositor opens it when it starts, through libglvnd, a C library that finds the right driver. Building needs neither of them.
- **What Nix does.** A whole Doma system is still built with Nix, which brings a GCC of its own. Only Doma's programs would need nothing but rustup. Whether Doma keeps NixOS is [a question of its own](FAST_CHANGES.md#4-does-doma-still-need-nixos).
- **What the tests start,** such as Git, OpenSSH, D-Bus and QEMU. They try Doma against the real thing.
- **The inside of the Rust compiler.** LLVM and its linker are C++, but rustup brings them finished.

Keyboard layouts and the tables for dead keys aren't code. They are text files, from [xkeyboard-config](https://gitlab.freedesktop.org/xkeyboard-config/xkeyboard-config) and [libX11](https://gitlab.freedesktop.org/xorg/lib/libx11), and stay as they are.

## Open

The owner decides these when their step comes.

| Question | Recommendation | Needed for |
| --- | --- | --- |
| Do the tests have to work with only rustup, too? | No, only building | Step 2 |
| Is encryption without an audit good enough? | For `crates/download`, yes. For the other two, wait until Graviola has an audit or has been in wide use for longer. The first goal waits with it | Step 3 |
| Should a fingerprint reader or a security key ever unlock Doma? | Nothing like that is planned, so take `unix_chkpwd`, although its manual advises against it. A test with the real one then has to notice when PAM changes how it is called. If one of them should, keep PAM in its one small program and count it as the system beneath | Step 5 |
| Does Doma write its own code for touchpads and pens? | Decide it after step 7. If it isn't clearly as good, `libinput` stays, and only the second goal is missing | Step 8 |
