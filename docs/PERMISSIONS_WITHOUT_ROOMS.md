# Permissions without rooms

Run apps with the owner's real `HOME`, project paths, installed tools and shared `localhost`. Today a [room](APP_ISOLATION_DESIGN.md) gives an app a private home, a FUSE view of files and a separate network. Signing in, building and pushing must work without **Allow everything**.

Keep the first-start window, Properties and Control Panel. Reuse [the rules](../crates/permissions/src/) and [permission service](../services/permissions/src/). Keep **No / Ask / Yes** and exceptions by app, action and target. Combine duplicate requests and offer one-time or remembered answers.

**Allow everything** sets the listed permissions to **Yes**. All **Yes** answers must leave enforcement active, including on first start. Use one launch path without trust levels. Protected files and Doma Keys still enforce their own rules.

## Prove these three things first

Only code and kernel configurations have been checked. Build three small Rust prototypes. Keep rooms in place if any check fails.

### 1. Identify the caller before it runs

Replace [grouping after launch](../services/session-manager/src/groups.rs) with a trusted launcher. Verify the package and use `CLONE_INTO_CGROUP` to start it in a protected cgroup v2. Check **Other programs** before execution. Shells and tools inherit the caller's restrictions. Prevent apps under the same user from changing groups, rules or other apps' processes. Shared services must authenticate the caller and authorize each action. Permission to open a link in Firefox grants no control over Firefox.

**Pass when** two Electron apps with opposite permissions stay distinct on first access, through a child that outlives its parent and through a shared service.

### 2. Control real files without FUSE

Grant read or change access before the system picker returns a project path. Extend [the guard's BPF LSM checks](../crates/protected/src/) to enforce decisions. Try `fanotify` with `FAN_OPEN_PERM` for unexpected opens. It cannot mediate every change and can release pending opens if the listener dies. Require independent enforcement. Listing a parent may reveal sibling names. A refused listing must return an error, never an empty folder.

**Pass when** an approved open resumes without retry, edits and atomic saves work, and links, creation, rename, deletion, timeouts and listener failure never grant unauthorized access.

### 3. Keep network decisions separate

Reuse [the address rules](../crates/room-net/src/right.rs). Identify the caller before `nsncd` and ask before DNS leaves the computer. Track names and addresses per app. Test cgroup BPF and nftables with NFQUEUE for TCP and UDP over IPv4 and IPv6. Check direct IPs, home devices and local services. Shared IPs and encrypted DNS limit attribution. Show the IP when unsure. Deny timed-out requests without saving an answer.

**Pass when** allowing one app leaves another blocked on the same address, even with cached DNS. Revocation ends active connections.

## Before removing rooms

Bind clipboard, screen, microphone and camera checks to the verified app through the compositor, portals and PipeWire. Cover direct device access.

Test Firefox sign-in with both an app link and a temporary loopback callback to a verified port. Claude Desktop must sign in, see external edits, build the selected project through Cargo and the selected Doma Build server, and push through Doma Keys without receiving the private SSH key. Keep other projects, denied domains and the microphone blocked for its children too.

Migrate answers, exceptions, app data and sign-ins without widening grants, exposing hidden data or overwriting profiles. **Empty folder** deliberately shows an empty directory. A denied listing returns an error. Where shared `HOME` cannot preserve a private view, keep that app in its room until migration is safe.
