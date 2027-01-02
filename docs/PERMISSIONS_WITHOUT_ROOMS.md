# Permissions without rooms

Run apps with the owner's real `HOME`, project paths, installed tools and shared `localhost`. Today a [room](APP_ISOLATION_DESIGN.md) gives an app a private home, a FUSE view of files and a separate network. Signing in, building and pushing must work without **Allow everything**.

Keep the first-start window, Properties and Control Panel. Reuse [the rules](../crates/permissions/src/) and [permission service](../services/permissions/src/). Keep **No / Ask / Yes** and exceptions by app, action and target. Combine duplicate requests and offer one-time or remembered answers.

**Allow everything** sets the listed permissions to **Yes**. All **Yes** answers must leave enforcement active, including on first start. Use one launch path without trust levels. Protected files and Doma Keys still enforce their own rules.

## Prove these three things first

**All three checks passed in separate guests on Linux 6.18.71.** The
combined check also passed. These are tests of the kernel mechanisms.
The [desktop and migration work](#before-removing-rooms) remains open.
Rooms stay in place. No file or build feature selects another launch path.

These runs on 2 January 2027 took turns. Times include starting the Nix
development shell, booting the guest and shutting it down. The programs
were built beforehand.

| Guest check | Result | Elapsed |
| --- | --- | ---: |
| Electron identity and surviving tools | Passed | 5.611 s |
| Real project files and unexpected opens | Passed | 4.432 s |
| Two-way callback, shared DNS and revocation | Passed | 7.404 s |
| Combined check with the original fixed worker | Passed | 4.424 s |
| Combined check with a verified executable and installed tool | Passed | 5.927 s |
| Combined check with the private display, fresh home and existing XDG profile | Passed | 8.274 s |
| Combined check with the profile lock and **Ctrl+V** expiry at `87e414ba6` | Passed | 36.148 s |

### 1. [Identify the caller before it runs](PROOF_IDENTITY.md)

Replace [grouping after launch](../services/session-manager/src/groups.rs) with a trusted launcher. Verify the package and use `CLONE_INTO_CGROUP` to start it in a protected cgroup v2. Check **Other programs** before execution. Shells and tools inherit the caller's restrictions. Prevent apps under the same user from changing groups, rules or other apps' processes. Shared services must authenticate the caller and authorize each action. Permission to open a link in Firefox grants no control over Firefox.

**Pass when** two Electron apps with opposite permissions stay distinct on first access, through a child that outlives its parent and through a shared service.

The launcher rejected a wrong digest. It then started the same Electron
runtime with Signal’s archive and Electron’s default app. The probes got
opposite microphone answers before either app’s own code ran. Each approved
tool got the same answer as its parent after that parent exited. No desktop,
browser or microphone was needed.

### 2. [Control real files without FUSE](PROOF_FILES.md)

Grant read or change access before the system picker returns a project path. Extend [the guard's BPF LSM checks](../crates/protected/src/) to enforce decisions. Try `fanotify` with `FAN_OPEN_PERM` for unexpected opens. It cannot mediate every change and can release pending opens if the listener dies. Require independent enforcement. Listing a parent may reveal sibling names. A refused listing must return an error, never an empty folder.

**Pass when** an approved open resumes without retry, edits and atomic saves work, and links, creation, rename, deletion, timeouts and listener failure never grant unauthorized access.

The guest exercised these operations on ordinary files with BPF LSM and
fanotify. A denied listing returned an access error. Closing the listener
denied the pending read and the next one.

### 3. [Keep network decisions separate](PROOF_NET.md)

Reuse [the address rules](../crates/room-net/src/right.rs). Identify the caller before `nsncd` and ask before DNS leaves the computer. Track names and addresses per app. Test cgroup BPF and nftables with NFQUEUE for TCP and UDP over IPv4 and IPv6. Check direct IPs, home devices and local services. Shared IPs and encrypted DNS limit attribution. Show the IP when unsure. Deny timed-out requests without saving an answer.

**Pass when** allowing one app leaves another blocked on the same address, even with cached DNS. Revocation ends active connections.

Two groups under one user exchanged an approved loopback callback. Only
one could reach the test site, including after the DNS cache was warm.
Revocation ended all four connections, TCP and UDP over IPv4 and IPv6.
The resolver and the internet were private test fixtures.

## Check one launch from start to revocation

The [combined check](../services/room/examples/managed/) uses the real
permission service on a private bus. Its [launcher](../services/room/src/managed.rs)
uses one protected group for the file rules, picker and network. It reads
the answers again after subscribing and before accepting a selection.
Remembering a Yes for a site lets that same launch continue. Taking back
the grant, adding a refusal or getting ambiguous address rules ends it.
Revoking network access stops the broker, closes sockets and ends the
test group. Losing the service also stops the run.

These named checks need no privileges. They cover a selection for one of
two apps, revocation, service loss and answers that still require a room.

```sh
tests/queue.sh cargo test -p doma-room --features managed-proof --example managed -- --exact \
  tests::chosen_is_live_only_for_its_app_and_revoking_stops_lookup \
  tests::remembering_a_site_keeps_the_launch_alive_until_the_grant_is_removed \
  tests::losing_the_service_stops_even_a_previous_yes \
  tests::refuses_unrelated_legacy_empty_or_cancelled_answers
```

The [combined guest](PROOF_LAUNCH.md) starts the verified worker twice.
The first launch gets a fresh home. The second keeps the contents of a
[made-up private XDG profile](PROOF_WORKFLOWS.md#a-checked-xdg-launch)
while using the real test home. The worker sees its private machine ID
at `/etc/machine-id`. The launcher still sees the original ID. The worker
cannot read or change the other private files. On first use and on
reopening the profile, the [profile lock](PROOF_WORKFLOWS.md#one-writer-during-a-change-of-home)
still prevented the driver from taking a shared lock after the worker
exited. The driver could take it when the broker finished.

Both launches used the installed Doma compositor on their own headless
display. Each worker read the sealed keymap and initially got no bytes
from either selection. With **Clipboard** still set to **No**, the
[fresh-home worker](PROOF_DESKTOP.md#direct-wayland) read both selections
after **Ctrl+V** and got no bytes again after two seconds. Both workers
pasted the original offers under **Yes** and copied text back.

The launcher stood in for the picker and called the permission service
directly. The worker could edit the project only after selection. It saw
an external edit, used the installed `grep` with the same restrictions,
failed to start a refused tool and resolved a test name through NFQUEUE.
Taking back network access killed each worker. The kernel reported an
empty group before the file rules were removed.

## When Firefox returns to the app

The [paired brokers](../services/room/src/managed/pair.rs) share one queue
and resolver socket across successive pairs in the same network namespace.
Each group has its own socket mark, picker
and live answers. Both must belong to the same user. The
[handoff](../services/room/src/workflow/sign_in.rs) checks both pidfds
against those exact launches before asking, after the answer and after
Firefox accepts the link. The app's gate decides whether to open it.
Only Firefox's network gets the temporary exception for the app's listener.
Losing permission on either side stops both launches.

The [combined guest](PROOF_WORKFLOWS.md#two-verified-workers-on-one-queue)
passed both returns with two verified fixture workers. Both used the pinned
display at once. Each could reach only its own existing test login in the
shared Home. Both original files stayed in place unchanged. The guest refused a
substitute listener, a second connection and a callback after cancellation
or expiry. Taking back network access from either app killed both groups.
Named checks without a VM also covered conflicting marks and another
launch of the same app. In a separate offline guest,
[Firefox 162.0.2 on the managed network](PROOF_WORKFLOWS.md#firefox-on-the-managed-network)
passed both returns with the same disposable profile at `2bcc592b5`.
Only the fixture caller used the
managed file rules. Firefox under those rules, Claude Desktop and a real
account remain untested.

```sh
tests/queue.sh cargo test -p doma-launch-proof -p doma-room --features doma-room/managed-proof --lib -- --exact \
  launch::callback::tests::only_the_reserved_listener_can_accept_and_nobody_can_listen \
  managed::pair::tests::the_queue_needs_distinct_marks_and_a_separate_browser \
  workflow::sign_in::tests::a_second_launch_of_either_app_cannot_take_the_handoff
tests/queue.sh cargo test -p doma-room --features managed-proof --example managed -- --exact \
  tests::losing_either_permission_cancels_the_handoff_and_both_networks
```

## Running one check in a guest

Follow [the rules for VM tests](../AGENTS.md#rules-of-the-owner).
Each command starting a guest needs permission and runs alone. Never run
the privileged examples on the desktop. On Doma or NixOS with KVM, the
[runner](../crates/small-vm/src/proof.rs) boots the running kernel with a
read-only store, a temporary root and no network adapter. Each invocation
runs one check, turns off the guest and fails if it misses its deadline.

Check `command -v cargo` and `doma-build-server status` first. Build the
runner and just the examples you need. Check `doma-build-server history`.

```sh
tests/queue.sh cargo build -p doma-small-vm
tests/queue.sh cargo build -p doma-launch-proof --examples
tests/queue.sh cargo build -p doma-protected --features projects --example project_files
tests/queue.sh cargo build -p doma-room-net --features network-proof --example shared_net
tests/queue.sh cargo build -p doma-room --features managed-proof --example managed
```

Set `electron` to the installed Electron ELF, `signal` to Signal's
`app.asar` and `default_app` to Electron's `resources/default_app.asar`.
These must be distinct installed files in the Nix store. The runner takes
their expected digests on the host. Set `nft` to the trusted executable
from nftables. The combined check also needs `dbus-daemon` and a Doma
compositor with managed client support in `/run/current-system`.

```sh
doma_permission_guest() {
  debug=${CARGO_TARGET_DIR:-target}/debug
  tests/queue.sh nix develop --command "$debug/doma-small-vm" proof "$debug/examples" "$@"
}

doma_permission_guest identity "$electron" "$signal" "$default_app"
doma_permission_guest files
doma_permission_guest network "$nft"
doma_permission_guest managed "$nft"
```

## Before removing rooms

Rooms stay in place. Separate guests passed the [owner bus check](PROOF_WORKFLOWS.md#the-launchers-connection-to-the-owners-bus)
and [both offline returns through Firefox](PROOF_WORKFLOWS.md#firefox-on-the-managed-network).
The second caller reopened its private data and kept its answers. The
combined guest checked a private `XDG_RUNTIME_DIR`, and the compositor
acknowledged a shared bitmap frame and released its buffer.
At `23552edde` the combined guest passed in 29.071 seconds, including
both versions of the [keyboard map check](PROOF_DESKTOP.md#direct-wayland).
In a separate offline guest, [galculator 2.1.4](PROOF_WORKFLOWS.md#an-installed-gtk-app-on-a-private-screen)
opened two verified windows and restored its private menu setting in a
populated Home with all eight permissions set to **No**.

In the [build and push guest](PROOF_WORKFLOWS.md#push-the-same-edit-from-the-verified-group)
a verified worker built and pushed an outside edit. After it exited, its
child still could not open the other project, resolve a refused cached
name or see the synthetic microphone. The [installed desktop](PROOF_DESKTOP.md),
Claude Desktop and an owner's real sign-in remain untested together.

Bind clipboard, screen, microphone and camera checks to the verified app through the compositor, portals and PipeWire. Cover direct device access.

The [verified PipeWire guest](PROOF_DESKTOP.md#capture-in-a-verified-guest)
recorded a synthetic tone and received an RGB frame in graphical
workers using their existing XDG sessions. The same workers checked
the sealed Wayland keymap, denied and allowed paste and both selections.
Opposite source permissions, direct connection refusals and both
revocations passed. Native capture with build, SSH, signed packages or
a sign-in callback, and tests with physical devices, remain open.

Test Firefox sign-in with both an app link and a temporary loopback callback to a verified port. Claude Desktop must sign in, see external edits, build the selected project through Cargo and the selected Doma Build server, and push through Doma Keys without receiving the private SSH key. Keep other projects, denied domains and the microphone blocked for its children too.

Migrate answers, exceptions, app data and sign-ins without widening grants, exposing hidden data or overwriting profiles. **Empty folder** deliberately shows an empty directory. A denied listing returns an error. Where shared `HOME` cannot preserve a private view, keep that app in its room until migration is safe.
