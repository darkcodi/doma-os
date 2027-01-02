# Permissions without rooms

Run apps with the owner's real `HOME`, project paths, installed tools and shared `localhost`. Today a [room](APP_ISOLATION_DESIGN.md) gives an app a private home, a FUSE view of files and a separate network. Signing in, building and pushing must work without **Allow everything**.

Keep the first-start window, Properties and Control Panel. Reuse [the rules](../crates/permissions/src/) and [permission service](../services/permissions/src/). Keep **No / Ask / Yes** and exceptions by app, action and target. Combine duplicate requests and offer one-time or remembered answers.

**Allow everything** sets the listed permissions to **Yes**. All **Yes** answers must leave enforcement active, including on first start. Use one launch path without trust levels. Protected files and Doma Keys still enforce their own rules.

## Prove these three things first

**All three checks are open.** The Rust prototypes and a combined check are
available. The privileged checks have not run. Rooms stay in place. No file,
build feature or successful unit test selects a different launch path.

### 1. [Identify the caller before it runs](PROOF_IDENTITY.md)

Replace [grouping after launch](../services/session-manager/src/groups.rs) with a trusted launcher. Verify the package and use `CLONE_INTO_CGROUP` to start it in a protected cgroup v2. Check **Other programs** before execution. Shells and tools inherit the caller's restrictions. Prevent apps under the same user from changing groups, rules or other apps' processes. Shared services must authenticate the caller and authorize each action. Permission to open a link in Firefox grants no control over Firefox.

**Pass when** two Electron apps with opposite permissions stay distinct on first access, through a child that outlives its parent and through a shared service.

### 2. [Control real files without FUSE](PROOF_FILES.md)

Grant read or change access before the system picker returns a project path. Extend [the guard's BPF LSM checks](../crates/protected/src/) to enforce decisions. Try `fanotify` with `FAN_OPEN_PERM` for unexpected opens. It cannot mediate every change and can release pending opens if the listener dies. Require independent enforcement. Listing a parent may reveal sibling names. A refused listing must return an error, never an empty folder.

**Pass when** an approved open resumes without retry, edits and atomic saves work, and links, creation, rename, deletion, timeouts and listener failure never grant unauthorized access.

### 3. [Keep network decisions separate](PROOF_NET.md)

Reuse [the address rules](../crates/room-net/src/right.rs). Identify the caller before `nsncd` and ask before DNS leaves the computer. Track names and addresses per app. Test cgroup BPF and nftables with NFQUEUE for TCP and UDP over IPv4 and IPv6. Check direct IPs, home devices and local services. Shared IPs and encrypted DNS limit attribution. Show the IP when unsure. Deny timed-out requests without saving an answer.

**Pass when** allowing one app leaves another blocked on the same address, even with cached DNS. Revocation ends active connections.

## Check one launch from start to revocation

The [combined check](../services/room/examples/managed/) uses the real
permission service on a private bus. Its [launcher](../services/room/src/managed.rs)
uses one protected group for the file rules, picker and network. It reads
the answers again after subscribing and before accepting a selection.
Revoking network access stops the broker, closes sockets and ends the
test group. Losing the service also stops the run.

These named checks need no privileges. They cover a selection for one of
two apps, revocation, service loss and answers that still require a room.

```sh
tests/queue.sh cargo test -p doma-room --features managed-proof --example managed -- --exact \
  tests::chosen_is_live_only_for_its_app_and_revoking_stops_lookup \
  tests::losing_the_service_stops_even_a_previous_yes \
  tests::refuses_unrelated_legacy_empty_or_cancelled_answers
tests/queue.sh cargo build -p doma-room --features managed-proof --example managed
```

**Pending privileged check.** Only on an authorized disposable machine
with the facilities in the three checks above, run the built
`managed --isolated` as root with a trusted `nft` and `dbus-daemon` in
`PATH`. It uses a private network, a temporary home and a fixed Rust
worker without privileges. The launcher stands in for the picker and
starts the run directly in the service. The worker must fail to open a
file before selection, edit it afterwards, remain locked out of another
project and resolve a test name through NFQUEUE. Success requires the
permission change to end the worker and the kernel to report an empty
group before the file rules are removed.

## Before removing rooms

The [desktop](PROOF_DESKTOP.md) and [sign-in, migration, build and push
checks](PROOF_WORKFLOWS.md) remain open. The combined check does not
exercise the installed session, a real browser or an owner's account.

Bind clipboard, screen, microphone and camera checks to the verified app through the compositor, portals and PipeWire. Cover direct device access.

Test Firefox sign-in with both an app link and a temporary loopback callback to a verified port. Claude Desktop must sign in, see external edits, build the selected project through Cargo and the selected Doma Build server, and push through Doma Keys without receiving the private SSH key. Keep other projects, denied domains and the microphone blocked for its children too.

Migrate answers, exceptions, app data and sign-ins without widening grants, exposing hidden data or overwriting profiles. **Empty folder** deliberately shows an empty directory. A denied listing returns an error. Where shared `HOME` cannot preserve a private view, keep that app in its room until migration is safe.
