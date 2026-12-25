# Doma OS

## Point. Click. Commit.

**Your desktop is the [NixOS](https://nixos.org/) configuration editor.**

Install an app, arrange your displays or choose which folders survive a reboot. Doma turns the choices you make in the GUI into a declarative system profile. You get a reproducible Linux desktop without writing Nix or opening a text editor.

**Rebuild from Git. Roll back a bad update. Share your entire setup with one link.**

*Doma OS is in the design stage. Explore the [implementation plan](#implementation-plan).*

## A desktop you can boot from a link

You post a screenshot of your Linux desktop. A minute later, someone replies.

> Can I get your dotfiles?

You send one link.

They open it in Doma and choose **Try**. A disposable virtual machine boots a copy of your desktop. They see the same wallpaper and yellow window tabs. They press `Super + K` and Krita opens. Even your keyboard shortcuts come along.

They can remap the shortcut, remove an app and choose **Save Profile As…** to keep their version. Applying it to their own machine is a separate step.

You can share just the look or include your apps, services and settings. Send a single `doma.toml` file, a bundle with assets or a link to a Git repository. Review the export before publishing. Doma leaves out credentials, sessions, personal files and Git history.

Once a profile is published, choose **Copy Link** to share that revision instantly. You can change your setup tomorrow and the link will still open the version in the screenshot.

## What happens when you click Install?

Open **Software**, find Krita and choose **Try** for a temporary session. Click **Install** to keep it. Doma adds Krita to your profile, builds the change and asks before activating it.

Set a shortcut in **Settings** and pick a wallpaper. The tray now shows three changes ready to review.

| Your changes | What the profile records |
| --- | --- |
| Installed Krita | Krita in the app list, with its version determined by the locked package set |
| Assigned `Super + K` | The shortcut and the app it launches |
| Changed the wallpaper | The image and how it fits the screen |

From the tray, review the Git diff, commit all three as *Set up my drawing desktop* and push to your private repository. That commit now describes a working drawing desktop you can rebuild on another machine.

## A desktop that feels like home

Doma borrows the compact controls, yellow window tabs and spatial folders of BeOS and [Haiku](https://i18n.haiku-os.org/userguide/data/export/docs/userguide/en/gui.html). The greeter, lock screen, Deskbar and apps share the same design. Apps have plain names like **Files**, **Settings** and **Software**.

### Everyday changes feel immediate

Drag a second monitor to the left of your laptop in **Settings**. The new layout takes effect immediately. If you don’t confirm it in time, Doma restores the previous layout. Night light, wallpaper and volume respond without a system rebuild.

When a change needs a build or a reboot, the tray tells you what is still pending. It also shows which edits need a commit and which commits have yet to reach your repository.

### You choose what survives a reboot

Doma starts each boot with a clean root filesystem. **Files** shows which folders are temporary, which are persistent and which inherit that choice from a parent.

Right-click your Projects folder and choose **Keep after reboot**. Doma moves the existing files into persistent storage and verifies them before switching over. Git records the rule. Your source files stay on your machine.

## New laptop. Same desktop.

Open your private profile repository on the new machine and choose a revision. Doma detects the new hardware and rebuilds your apps, services, shortcuts and appearance. Press `Super + K`. There’s Krita.

| What you need | Where it comes from |
| --- | --- |
| Apps, versions, services, desktop settings and persistence rules | The selected profile, assets and locked inputs |
| Disk layout, device settings and machine identity | Local setup on the new computer |
| Personal files and application data | Your backups |
| Private credentials | Your recovery key for encrypted secrets, or a fresh sign-in |

**Going offline?** Choose **Share → Export to ISO**. Put the full system on a USB drive to try or install it without a connection. A lightweight image downloads the pinned packages when you need them.

**Bad update?** Boot the last working system generation. Compare the two revisions in Git and decide which changes to keep.

---

## Implementation plan

Start with a working Files window on a private virtual screen. Prove that a change made in the GUI produces the right profile diff, survives a reboot and can be replayed by a second agent. Use the same profile loader for the desktop, previews, tests and installer.

<details>
<summary><strong>Desktop, declarative profiles and activation</strong></summary>

Build Doma’s own Wayland compositor, session manager, greeter, lock screen, Deskbar, tray, notifications and core apps in Rust. Support third-party apps through Wayland and XWayland. Compare reusing [Olo](https://github.com/benmyles/olo) components with starting from [Smithay](https://github.com/Smithay/smithay). The fork decision remains open.

### Declarative configuration

Use NixOS for immutable packages, drivers, services and system generations. Pin inputs in [flake.lock](https://wiki.nixos.org/wiki/Flakes). Reset the root filesystem at boot and preserve only explicitly selected state with [Impermanence](https://github.com/nix-community/impermanence).

The GUI and CLI share a Rust service that validates and edits TOML profiles. NixOS and [Home Manager](https://github.com/nix-community/home-manager) modules consume them. Separate shared preferences and assets from host-specific hardware settings. Each setting declares scope, storage and activation mode.

| Activation | Examples | Behavior |
| --- | --- | --- |
| Immediate | Volume, brightness | Apply directly |
| Live reload | Wallpaper, night light, displays | Refresh without rebuilding. Revert unconfirmed display changes |
| Rebuild | Packages, services | Build first, then authorize activation |
| Reboot | Kernel | Prepare the next boot and retain a working generation |

### Core workflows

- **Files** marks temporary and persistent folders, including inherited rules. “Keep after reboot” migrates and verifies data before activating the rule. Only the rule enters Git.
- **Settings** manages Wi-Fi, Bluetooth, displays, appearance and shortcuts. Keep sessions local. Encrypt portable secrets with [agenix](https://github.com/ryantm/agenix) and store a recovery key off-device.
- **Software** offers Try, Install and Remove. Permanent changes update the profile. See [Sekka’s Yukimi](https://sekka.computer/yukimi/).
- **Updates** checks for security fixes, tests dependency updates and supports [rollback](https://wiki.nixos.org/wiki/Nixos-rebuild).
- **Tray** shows pending activation, uncommitted edits and unpushed commits separately. Review the diff, commit selected changes and push.

</details>

<details>
<summary><strong>Sharing, previews and trust</strong></summary>

**About Doma → Sources** shows two independent choices and their running revisions. Try a new desktop style on the current build, or boot the author’s exact pairing of build and profile.

| Source | Accepted inputs |
| --- | --- |
| Doma build | Official release, fork URL with branch or commit, local source folder including uncommitted edits |
| System profile | Single TOML file, folder, portable bundle, Git repository or HTTPS link to a bundle, repository or entry file |

### From someone else’s desktop to your own

1. **Open** a file, drop a folder or paste a URL. Use `doma.toml` at the root unless an entry path is specified. Resolve relative includes and assets within the source root. Reject cycles, missing inputs and paths that escape it.
2. **Try** boots a disposable VM. Show the differences from the current profile. Edit through Settings and Software. Discard changes on exit unless saved.
3. **Save Profile As…** saves a local copy of the profile with the changes made during preview. Keep a reference to the original source. The user can commit the copy and push it to a repository of their choice.
4. **Use on This Machine** requires a separate review and authorization. Preserve local hardware settings, disks, identities and secrets. Keep a bootable rollback generation.
5. **Share** exports a self-contained file, a folder or bundle with assets, or a pinned link. Offer appearance only or the full portable system, including apps and services. Preview the export. Exclude secrets, sessions, personal files and Git history. List any local prerequisites.

### Reproducibility and trust

Pin branches to commits and downloaded files to content hashes. Give each immutable snapshot an ID covering the schema, entry point, profile, assets, Doma source and [locked Nix inputs](https://nix.dev/manual/nix/stable/command-ref/new-cli/nix3-flake.html). Preview and activate the same snapshot. Following upstream is opt-in. For unpublished changes, send a bundle or explicitly publish the reviewed snapshot before copying a link.

Validate shared TOML as data and apply allowed settings through trusted modules. Evaluate, build and run unfamiliar code only in disposable VMs without host credentials, writable host mounts or permission to activate on the host. Opening a link never installs anything.

</details>

<details>
<summary><strong>Live USB, offline installation and lightweight images</strong></summary>

**Share → Export to ISO** builds a bootable image in one click using the last selected mode. Record the source snapshot for each generation. Default to the running generation and **Fully Offline** on first use. Also accept a saved generation or uncommitted local changes. Show the snapshot ID, target architecture, hardware compatibility, estimated ISO size and required download before building.

| Mode | On the USB drive | On the destination laptop |
| --- | --- | --- |
| **Fully Offline** | Full live desktop, installer, pinned profile, assets and prebuilt target system with all required packages, drivers and firmware | Try, install and boot the installed desktop without a network connection |
| **Lightweight** | Minimal live environment with networking, installer, pinned manifest and trusted cache locations | Download and verify missing components once, then reuse them for the full preview and installation |

Build both images from the same reviewed export. Exclude credentials, personal state and machine identities. Use the [NixOS ISO builder](https://nix.dev/tutorials/nixos/building-bootable-iso-image.html) and [isoImage.storeContents](https://github.com/NixOS/nixpkgs/blob/master/nixos/modules/installer/cd-dvd/iso-image.nix) to bundle the target system separately from the live environment. For offline export, verify that the image includes every dependency for live boot, installation and first boot on the declared hardware target. If a pinned dependency is unavailable, identify it and never silently substitute a newer version.

- **Save ISO** writes the image and checksum. **Write to USB** shows the device model and capacity, confirms erasure separately and verifies the written image.
- **Try Doma** boots a temporary session without writing to internal disks. Offer **Install Doma** both at startup and inside the live desktop.
- **Install Doma** checks hardware support and verifies the payload before changing disks. Show the destination and partition plan, then require confirmation. Generate the host configuration from the detected hardware and new disk IDs. Generate fresh host keys. Preserve the exported apps, versions, appearance and editable profile for future updates.

Use [disko](https://github.com/nix-community/disko) for disk layouts. Consider [nixos-anywhere](https://github.com/nix-community/nixos-anywhere) for remote installation.

</details>

<details>
<summary><strong>Agent development and testing</strong></summary>

Build the test harness alongside the first working Files window. An agent should edit, rebuild, inspect, interact and replay failures while the owner keeps working. Follow [Olo Agent Screens](https://olo-desktop.com/assets/manual) for independent desktops, named controls and human takeover.

### First implementation target

Start with a thin Rust CLI over Git, Cargo and Nix. Use the same driver locally and in CI. Deliver it in three steps.

1. **One window.** Open Files on a virtual screen with a temporary home. Right-click the Sample folder, choose “Keep after reboot” and verify that the test profile gains exactly one rule.
2. **One regression.** Open Sample, select its Projects subfolder and verify that Files shows inherited persistence without adding a second rule. Restart only Files, replay the scenario from a clean profile and commit the fix with its test.
3. **Two agents.** Run independent edits concurrently. Test the combined result before merging. Add VM and hardware checks as system features land.

The proposed CLI takes an agent from a failing case to a local commit. Run the remaining commands inside the task shell opened by `start`.

```sh
doma dev start files-inheritance --case files.persistence
doma dev inspect --id files.persistence --json
doma dev watch --background
# Edit the Files persistence logic and its regression test in the task worktree.
RUN_ID=$(doma dev check --explain --print-run-id) &&
    doma dev commit --run "$RUN_ID" -m "Show inherited persistence in Files"
```

- **Start** opens the task in a [pinned development environment](https://nix.dev/manual/nix/stable/command-ref/new-cli/nix3-develop.html), checks prerequisites and runs the baseline. A short `AGENTS.md` maps components to commands and tests. Save the base commit, task scope, diff, known failures and next command so another agent can resume.
- **Inspect** maps an action or status in the running app to its Rust source, profile key and closest runnable scenario. Keep source locations in development builds only. Allow recording a test interaction with synthetic data as a regression case.
- **Watch** restores the fixture and reruns only the selected case after each edit. Reload theme data directly. Rebuild and restart only affected Rust binaries. Cancel superseded work and reject late results. Match each presented frame to the requested build and run IDs. Mark the previous frame stale on compilation failure.

Keep profile logic, apps and platform adapters in separate Rust crates. Test rule inheritance without a compositor or system services. Verify the user interaction in Files.

### One session per task

- Run the same compositor on hardware, nested inside Olo or headless. Give each agent task its own headless compositor with configurable monitors, scale, rotation and hotplug.
- Sandbox each agent and its test processes together. Provide a task branch, [Git worktree](https://git-scm.com/docs/git-worktree), private [Cargo target directory](https://doc.rust-lang.org/cargo/reference/build-cache.html), temporary home, Wayland socket, D-Bus session, clipboard, browser profile and virtual input seat. Deny access to host input devices, session sockets and credentials. Let the host driver manage Git metadata outside the sandbox.
- Bound total compiler, linker and VM concurrency across agents. Prioritize interactive reruns over background checks. Share immutable dependency artifacts across trusted tasks. Keep writable caches private. Evaluate [Crane](https://github.com/ipetkov/crane) for CI dependency reuse.
- Let the owner watch live, pause or take over. On takeover, drop queued agent input and reject new input until explicit handback. On timeout, stop the test processes and discard temporary state.

### Boot the exact change under test

The GUI, CLI, agents and CI use one resolver. Snapshot local edits and selected new files without staging, committing or pushing. Watch mode creates a fresh snapshot per change, reuses builds and reruns affected scenarios.

```sh
doma test ./profiles/amber/doma.toml --source . --watch --screen --case files
doma test ./profiles/amber --source . --vm --case reboot
doma test https://example.org/amber/doma.toml --vm --case desktop
doma replay ./amber-failure.doma
```

Return a run ID, snapshot ID and inspectable screen. Use warm screens for trusted UI edits and clean VMs for boot, persistence or unfamiliar sources. Compare two revisions side by side with identical fixtures and report visual, control-tree and profile differences.

Package a failing snapshot, source edits, architecture, scenario and fixture for replay from a file or explicitly shared URL. Keep runs private by default. Review code, logs and screenshots before export.

### See, act, verify

Expose a versioned local API through a CLI with JSON output and an optional MCP adapter. Authorize each agent for its own session. The proposed CLI below tests a temporary folder named Sample with a child named Projects.

```sh
doma screen create files-test --fixture temporary-home --size 1440x900
doma screen run files-test --wait-ready -- files
doma screen tree files-test
doma screen click files-test --role folder --name Sample --button right
doma screen click files-test --id files.keep-after-reboot
doma screen wait files-test --id files.persistence --value persistent --timeout 10s
doma screen open files-test --role folder --name Sample
doma screen click files-test --role folder --name Projects
doma screen wait files-test --id files.persistence --value inherited --timeout 10s
doma screen capture files-test --window files --out result.png
doma screen diff files-test --profile
doma screen destroy files-test
```

- Expose stable IDs, roles, names, bounds, focus, state and actions. Evaluate [AccessKit](https://github.com/AccessKit/accesskit) for Doma apps and [AT-SPI](https://gnome.pages.gitlab.gnome.org/gtk/atspi2/index.html) for third-party apps. Fall back to pixels and virtual input.
- Support semantic actions and real hit testing through the virtual seat, including typing, scrolling and dragging. Wait for targets and presented frames with deadlines. Reject ambiguous or stale targets.
- Return changed controls and frame IDs after actions. Fetch a window, region or screen image on demand. Assert both the rendered result and the underlying profile change.
- Run a sequence of actions, waits and assertions in one request. Stop at the first failure and return the failed step, relevant controls and a cropped image. Keep the session open for inspection.

### Pick the cheapest test that can catch the defect

| Change | Shortest useful test |
| --- | --- |
| Theme | Reload the theme in a running app and compare the same window before and after. Pin fonts, locale, clock, seed and scale |
| Settings or service | Test the state transition without a compositor. Simulate delayed replies, permission denial and device loss. Replay the same contract against the real service in a VM |
| App or shell | Reuse a warm session, [incrementally build](https://doc.rust-lang.org/cargo/reference/profiles.html) the affected Rust package, restart it and replay the failing scenario |
| Compositor | Restart only the test session. Exercise focus, scaling, hotplug and input isolation |
| System or security | Use [NixOS VM tests](https://nix.dev/tutorials/nixos/integration-testing-using-virtual-machines.html) for boot, login, lock, persistence, updates and rollback. Use fresh [disk overlays](https://www.qemu.org/docs/master/system/images.html) over a pinned base. Always cold-boot installation and boot tests |

**Check** freezes the selected changes and explains the test plan. With `--print-run-id`, send diagnostics to stderr and print only the passing run ID to stdout. Combine [Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) and [nextest filters](https://nexte.st/docs/filtersets/) with an explicit map for assets, IPC, schemas and Nix modules. Run the previous failure first, then affected consumers. Broaden checks for lockfiles and shared contracts. Run the full suite on unmapped changes and periodically to catch selection gaps.

Return the first actionable failure as JSON with source location, expected and actual values, build ID and replay command. Keep full logs, input events, UI tree and image diffs in the replay bundle. Require explicit review of visual baseline changes. A passing retry must retain the first failure.

### Commit and integrate

**Check** builds a candidate [Git tree](https://git-scm.com/docs/git-write-tree) from the task base and selected changes using a temporary index. Test that tree in isolation. **Commit** takes the passing run ID. Reuse results only for identical tree, base, target, toolchain, locks, features, fixture and test plan. Recheck changed inputs and commit exactly the passing tree. Leave unrelated edits and the owner’s index untouched.

Commit locally on the task branch. Keep publishing and host activation separate. Before merging, test the combined tree against the latest main branch, especially when multiple agents changed a shared interface. Run release checks on a clean Nix build. Cover real GPU, suspend, hotplug and lock behavior on supported hardware.

### Measure the loop

Benchmark a theme edit, a Files logic edit and a shared profile schema change with one and two agents. Track median and p95 time from save to first correct frame, first failure and verified commit. Separate queue, [compile and link](https://doc.rust-lang.org/cargo/reference/timings.html), startup and test time. Report cold and warm results separately, including retries and cache hits. Optimize the largest measured delay first.

### Optional assistance on the live desktop

Default to no host access. A separate Doma broker may share one user-selected window read-only via [ScreenCast and PipeWire](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html). Require separate consent for a filtered control tree when available. Exclude authentication and lock surfaces. Show a sharing indicator and stop on revocation, timeout, window close or lock. Never save live content in test artifacts. Defer live input control.

</details>

<details>
<summary><strong>Acceptance tests</strong></summary>

1. Run two agents concurrently while the owner types. The agents must see only their own sessions. Host focus, pointer and clipboard must remain unchanged. Takeover must block new agent input immediately.
2. Persist one populated folder and leave a second temporary. Reboot the test VM. Verify saved contents and removal of the temporary folder.
3. Change the wallpaper, install an app and push from the tray. Boot a clean VM from that commit without copying home. Verify both changes. Personal files require separate backups and accounts may require sign-in.
4. Share one window, then revoke access. Verify that other windows stay private and that both pixels and control updates stop.
5. Open the same multi-file profile from a folder, bundle and pinned URL. Verify matching apps, theme and wallpaper. Customize the preview and choose **Save Profile As…**. Verify that the copy includes the edits and nothing was pushed or activated. Commit the copy to a new repository and boot it in a VM. The original source and host configuration must remain unchanged.
6. Reproduce a failing local test on a second agent from its bundle after the original workspace changes. Include a new, untracked asset. Verify the same snapshot ID and failure. The original Git index must remain unchanged.
7. Advance a shared branch after preview. Activation must use the reviewed snapshot. A missing asset or an include outside the profile root must stop import before any host change.
8. Boot the offline ISO in a clean VM without a network adapter or shared Nix store. Try Doma, verify the disk is untouched, install, eject the ISO and reboot. Check the pinned app versions, services and wallpaper.
9. Repeat with the lightweight ISO. Interrupt a download and confirm the destination disk stays untouched. Resume, install and compare the result with the offline installation from the same snapshot.
10. Save two edits rapidly and make the older build finish last. Its frame and test results must never replace the newer run. Break compilation and verify that the previous frame cannot pass.
11. Edit a selected file after a passing run. Verify that commit checks rerun for the new tree, exclude an unrelated staged edit and preserve the owner's index.
12. Make two branches pass independently but fail together. Block integration and return a replayable failure for the combined tree.
13. Change only a theme color. Verify a fresh frame with no Rust compilation, system rebuild or VM boot. Then change the shared profile schema and confirm tests run for every affected app.

</details>

<details>
<summary><strong>Browser preview experiments</strong></summary>

First, reuse the **nested compositor** from agent tests. [TryNix](https://trynix.dev/) documents [Weston and Sway running inside a tab](https://github.com/fzakaria/trynix/blob/main/docs/gui.md). Doma compatibility remains unverified.

1. Build an `aarch64-linux` demo from the same shareable profile snapshot in CI. Publish only the reviewed, secret-free runtime closure to a signed cache. Let the recipient open the preview link in a browser or import that profile into Doma.
2. Run Doma in [Unkernel](https://github.com/pithings/unkernel) as a nested Wayland client of [wland](https://github.com/pithings/wland) in the page. Start with software rendering so the nested backend can run without a DRM render node.
3. Verify typing, dragging and a theme change. Measure transfer size, memory, first frame and input latency. Keep boot tests in a full VM.

| Alternative | Fit |
| --- | --- |
| [WebVM](https://github.com/leaningtech/webvm) | CheerpX emulates Linux syscalls and demonstrates Xorg. Lower priority for a Wayland compositor |
| [v86_64](https://github.com/portlandhodl/v86_64) | Experimental local x86-64 boot with limited RAM and software graphics |
| QEMU/KVM + [noVNC](https://github.com/novnc/noVNC) | Validate full NixOS in a disposable server VM. The browser displays the remote session |

</details>
