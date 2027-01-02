# A verified program in the combined check

The [combined check](PERMISSIONS_WITHOUT_ROOMS.md#check-one-launch-from-start-to-revocation)
passed in a disposable guest on Linux 6.18.71. It uses the real permission
service on a private bus, a private network and a headless Doma display.
It covers a fresh Home, a [first XDG launch and reopen](PROOF_WORKFLOWS.md#first-launch-in-a-populated-home)
in a populated Home and an existing test profile.
No installed session starts this launcher.

## What the launcher trusts

In the disposable guest the trusted side supplies the app ID, an ELF and its expected
SHA-256 together. The [launcher](../crates/launch-proof/src/launch.rs)
checks the path and the open file, then uses that descriptor for both the
kernel grant and `execveat`. The test runner supplies the digest from the
host. The test app ID includes the digest. Neither a name from the app nor
a PID in its messages can select a different set of answers.

The [broker](../services/room/src/managed/launch.rs) starts the program
inside its supervised run, after subscribing and reading the answers
again. For each installed tool it asks the app's gate about **Other
programs**, using the name from the canonical store path. A refusal leaves
the executable out. An answer for just one start can be consumed by only
one exec. A later restriction on a previously allowed tool ends the run.

The [kernel checks](../crates/protected/src/projects/kernel.rs) permit
reads of the read-only Nix store for libraries. The exec hook checks only
the actual executable inode. Neither a project nor the store grants
execution to its contents. The launcher pins the chosen files, compiles
the syscall filter and creates the child directly in the protected group.
The child drops root, supplementary groups, the launcher's environment
and all unrelated descriptors. It enters the real home supplied by the
fixture and receives its path in `HOME`. Its children inherit these limits.

## An installed app from Nix

The managed [broker](../services/room/src/managed/launch.rs) can now ask
the guard for an app by its exact desktop ID, such as `galculator`.
`Broker::installed` connects to the fixed system bus and checks that the
guard’s unique connection belongs to root. Only root can ask. The
request contains no package, path, hash or command to execute.

The [guard](../services/guard/src/files/store/installed.rs) reads the two
links in the current app set without following them. The desktop entry
must have that same ID in the package, and its main `Exec` must name the
executable that the set links from `bin`. Both must be regular files of
the **same output**. The guard applies its existing [proof of where an
output came from](PROTECTED_FILES.md#which-program-it-is). The owner's
list of apps and the names in the store cannot prove that by themselves.

This first case covers ordinary opens of a direct ELF, with at most one
file or URL placeholder. A script, a recognized Nix wrapper, a second
possible desktop ID, a terminal command or an unsupported entry keeps its
room. The guard hashes the open image and checks that the output and the
current set still match. The broker checks the returned ID, opens the
protected store file, verifies its digest and keeps that descriptor for
the kernel grant and execution. An absent or older guard cannot supply
the proof.

The package proves identity only. No answer about an app's files, XDG
support or first launch follows from it. The named guard tests use a
disposable store. The separate
`files::store::tests::installed_desktop_in_a_read_only_store` check takes
an immutable set, desktop ID and expected program in `DOMA_PROOF_SET`,
`DOMA_PROOF_APP` and `DOMA_PROOF_PROGRAM`. It asks Nix offline about that
one output, checks the desktop entry, and pins the program without
executing it. It substitutes the selected set for the active profile
and does not call the installed system service.

## Asking before the first process

The only part of an ordinary open that can come from the request is the
desktop ID. [`Login::run_installed`](../services/room/src/managed/login.rs)
uses the [launcher](../services/room/src/managed/start/session.rs) for the
verified login. It asks the guard through `Broker::installed`, checks the
pinned executable against that ID and reads
the browser hint from the same package's verified desktop entry. It
passes no command, arguments or files to `Start`.

The [root launcher](../services/room/src/managed/client.rs) runs a second
copy of its own installed `doma-room` as the owner. It drops all extra
groups, root privileges, the environment and unrelated file descriptors
before executing that copy. The pair shares one private socket. The child
checks the original root parent's credentials and process handle. The
parent checks the child's identity and that both run the same installed
file. Closing the run ends the child, even when the owner cancels.

Only the [child](../services/room/src/managed/client/owner.rs) connects to
`/run/user/<uid>/bus`. It subscribes before looking up the permission
service and portal. It checks both unique names and the bus's process
handles and user IDs against the installed programs. Neither process can
belong to a managed app. Root checks the same handles independently.
The child asks the portal to stay open until that connection ends. Loss
of either name, either process or the connection ends the run, including
while a window waits for an answer. The five-second limit on setup leaves
the owner time to answer the window.

The private socket accepts one verified start request. Only this app's
record can come back from `Apps`. Only the run returned by `Start` can ask
questions or report use. Changes to permissions still go through Doma's
windows, and the authenticated portal reports a selection directly.

Only a matching, decided answer with a run ID can create a group.
**Cancel** returns without one. An old unrestricted profile or an
**Empty folder** answer still needs a room. The same client connection
stays with the live answers. No installed session selects this path.

For a direct ELF with known XDG support the trusted session must check
the exact pinned file and its installation history. There is no default
list of eligible apps. The session supplies Home, the owner's user and
group IDs, a verified display and a free group slot. Only [the installed network
queue](PROOF_NET.md#successive-launches-on-one-queue) supplies the routes.
The app gets no extra arguments or tools. The broker supervises the group
until its last member leaves and returns the original child's exit status.
Cancel and revocation have separate results. Errors never select another
launch path. A picker still reading a request loses access to the policy
when the group ends.

In the combined guest the two main workers use the same startup code
after the fixture verifies its fixed image. The guest makes a hard link
to its driver named `doma-room`. It runs the real permission service in
that process on a private bus. The service checks the calling executable
as usual. A stand-in for the window clicks **Cancel** and then **Start**
on the next open. Another connection tries to use the resulting run
before the original connection chooses the project. This exercises
neither the installed launcher binary nor the installed services.

The separate [owner bus check](PROOF_WORKFLOWS.md#the-launchers-connection-to-the-owners-bus)
passed at `a0b3c3bd7` in 6.901 seconds on Linux 6.18.71. In this guest the
permission service and portal ran as separate programs under a temporary
account. The root driver used the owner client for **Start**. It got
**Yes** for Internet and **No** for Microphone. Stopping the permission
service ended supervision and the earlier **Yes** stopped working while
the original portal was still alive. This checked saved answers without
starting an app or signing in to a desktop.

```sh
tests/queue.sh cargo test -p doma-room --features managed-proof --lib -- --exact \
  managed::client::owner::tests::a_socket_of_our_own_cannot_stand_in_for_a_root_parent_or_service \
  managed::client::owner::tests::only_one_app_and_one_run_can_cross_the_private_pair \
  managed::client::owner::tests::files_and_a_substituted_start_are_never_forwarded \
  managed::an_unfinished_picker_cannot_keep_or_change_the_retired_policy \
  managed::start::tests::earlier_or_broken_records_stop_the_open_before_start_on_the_same_connection \
  managed::start::tests::only_an_explicit_answer_for_the_verified_app_can_start \
  managed::start::tests::replacing_the_service_during_or_after_start_loses_the_run
```

## An Electron app from a signed Debian repository

The optional `downloaded-proof` feature of `doma-room` adds
[Broker::downloaded](../services/room/src/managed/package.rs). The trusted
launcher supplies the app ID, package name and exact version. The
[offline check](../crates/debian/src/signed.rs) verifies the cached extrepo
directory with Doma's copy of Debian's key, checks the publisher's key,
the detached signature and expiry of its Release, then the Packages index.
It checks the size and SHA-256 of a private copy of `original/0.deb`.
Missing evidence keeps the app in its room. The installed files, search
results and local download records cannot authorize a launch.

The managed example's reader drops root and uses Landlock and seccomp
before unpacking. Only the fresh `usr/lib/<package>` tree is kept.
Links and special files fail the check. The launcher takes ownership,
removes write access and checks the executable and `resources/app.asar`
again after moving them into place. The broker keeps the tree for the
group, grants reads and permits execution of the checked image alone.
The launcher accepts no extra arguments for this package.

The trusted launcher also supplies the exact, canonical output of
[Doma's usual Linux](../nix/rooms/fhs.nix) in the read-only Nix store.
Never take it from a link in the owner's home. The
[runtime check](../crates/launch-proof/src/launch/runtime.rs) accepts
the x86-64 Debian interpreter and an Electron package with its own
`libffmpeg.so` beside it. It reads the ELF dependency lists and required
version names recursively. Other libraries must come from the store.
Missing or incompatible libraries keep the app in its room.

Only in the child's private mount namespace, the launch puts the pinned
library directory over the NixOS stub at `/lib64`. Its `LD_LIBRARY_PATH`
names only that store directory. The kernel still executes the pinned app.
The loader gets no permission to start as a separate program.

The offline check verified the signed Claude Desktop 20.12914.0 package,
the executable, `app.asar` and 91 shared objects including the loader.
It refused a missing or replaced `libffmpeg.so`. This reads metadata
without running package code. It cannot check every symbol or libraries
opened later. The guest checked the [mount helper](../crates/launch-proof/src/launch/mounts.rs)
with a read-only store directory mounted on a temporary folder. It saw
the same executable inode and the mount still allowed execution. The
launcher’s folder stayed empty.

```sh
tests/queue.sh cargo test -p doma-debian --lib -- --exact \
  signed::tests::local_download_records_are_not_package_provenance \
  signed::tests::release_binds_the_suite_expiry_and_exact_index_hash \
  fetch::tests::files_appear_only_after_their_size_and_checksum_match
tests/queue.sh cargo test -p doma-room --features downloaded-proof --lib -- --exact \
  managed::package::tests::a_package_cannot_borrow_another_apps_files
tests/queue.sh cargo test -p doma-launch-proof --lib -- --exact \
  launch::runtime::tests::the_interpreter_and_its_search_paths_cannot_come_from_the_user \
  launch::runtime::tests::an_incompatible_library_keeps_the_app_in_its_room
```

For `managed::package::tests::offline_publisher_and_bundled_runtime`, set
`DOMA_DEB_FIXTURE` to a disposable home with only the copied public
`.cache/doma/debian/<arch>` directory and the app's original archive at
`.local/share/doma/downloads/debian.<id>/original/0.deb`. Supply the full
`DOMA_DEB_ID`, `DOMA_DEB_NAME` and `DOMA_DEB_VERSION`. For this test only,
set `DOMA_DEB_RUNTIME` to the canonical `/nix/store/…-doma-usual-linux`
output. Run the named ignored test as an ordinary user with the
[returned test program](TESTING.md#remote-rust-builds).

### The signed image in the managed guest

On 2 January 2027 the [identity check](../services/room/examples/managed/claude.rs)
passed on Linux 6.18.71 in 42.827 seconds, including the development
shell, boot and shutdown. **Claude Desktop stopped during startup.** No
installed launch uses this path.

The [runner](../crates/small-vm/src/proof/claude.rs) copied only the public
archive, the extrepo index and signature, the publisher's key, Release,
Release.gpg and Packages. It rejected links and checked the seven digests
before sharing the copies. The guest repeated the signature, expiry and
package checks, unpacked the archive as the test user and sealed the tree
as root. The public Release expires on 30 January 2027. Changed or expired
evidence stops the check.

The guest used a made-up XDG profile, a headless Doma compositor and
**No** for every listed permission. It had no network adapter. The broker
installed the file rules and verified the Wayland connection. When the
loader opened the bundled `libffmpeg.so`, fanotify held that open before
Electron's main function. The test matched the live pidfd to the protected
group, the running image to the signed executable and the child's
`/lib64` to the read-only store directory. It checked the XDG paths,
empty supplementary groups, no new privileges and the active syscall filter.

After the loader continued, the first guest recorded denials of `prctl`,
`statfs`, `openat` and `write`. The last denial was `socketpair` with
`EPERM` (x86-64 syscall 53). A second run took 41.497 seconds. A kernel
event filtered to that process and denial recorded only the three numeric
arguments, 1, 5 and 0. The request was for an `AF_UNIX` pair of type
`SOCK_SEQPACKET` with protocol 0 and no flags. Both runs ended with
`SIGTRAP`.

The launcher first permitted that exact `socketpair` call only for the
verified, bundled runtime. Each seccomp rule checks all three
arguments. The [kernel rules](PROOF_FILES.md#a-private-build-listener)
are in place first, even without a build listener. The pair cannot bind
a name or carry descriptors. Other launches still cannot create a pair.

With this rule the identity check passed in 42.222 seconds. There was
no longer a `socketpair` denial. The next denials were `shutdown`
(`EPERM`) and `write` (`EACCES`), followed by `SIGTRAP`. The trace
did not identify the descriptors or establish the cause of the exit.
The broker stopped the group and checked that it was empty. Reading
`app.asar` from the running app, opening a window, signing in and
restoring a session remain unverified.

A separate run with the same made-up profile and permissions took
43.523 seconds. The guest temporarily directed standard error to a
private anonymous pipe. The launcher read at most 8 KiB, reported only
the category **fatal sandbox check** and discarded the text. The
`write` denials disappeared. The `shutdown` denial and `SIGTRAP` remained.

A follow-up in 42.344 seconds kept the same limit and matched only known
source names, line numbers, error codes and types of failure. Chromium
reported a fatal check in `sandbox_host_linux.cc` at line 41 with
`EPERM` immediately after the denied `shutdown`.

The signed runtime can now close one direction of a socket it holds.
The filter checks the direction, not the descriptor number. The kernel
file rules still prevent the app from receiving another process's sockets.
Other launches cannot call `shutdown`. A single call with `SHUT_RDWR`
still fails for all launches.

In 42.819 seconds the next guest recorded successful calls to
`shutdown(5, SHUT_RD)` and `shutdown(6, SHUT_WR)`. **Startup still
stopped.** The last denial before `SIGTRAP` was `pipe2` with `EPERM`
(x86-64 syscall 293). The trace did not establish its flags or whether
that denial caused the exit. Chromium's sandbox remains required.

Only the signed runtime on a verified display can now request all four
combinations of `O_CLOEXEC` and `O_NONBLOCK` at `pipe2` creation. Packet,
notification and unknown flags are refused. This check governs creation.
It does not change the existing `fcntl` rules for an open descriptor.
An [ordinary display client](#the-private-display) needs `O_CLOEXEC`
and may include `O_NONBLOCK`. The kernel file rules refuse filesystem
FIFOs and transfers through unrelated sockets.

The [diagnostic](../crates/launch-proof/src/launch/startup.rs) for the
signed guest and the [GTK guest](PROOF_WORKFLOWS.md#an-installed-gtk-app-on-a-private-screen)
uses a private nonblocking pipe for standard error. Only the launcher
makes the pair. It reads at most 8 KiB once and can report a fixed
category. The app's words never leave the pipe reader or decide access.
Normal launches keep standard error on `/dev/null`.

The next guest took 43.333 seconds. The kernel reported a successful
`pipe2`. The last denial before `SIGTRAP` was `clone3` with `EPERM`
(x86-64 syscall 435). There was no recognized fatal message. The check
did not establish what the app was trying to start or why it exited.

For the signed image the [child filters](../crates/limits/src/calls.rs)
return `ENOSYS` for every `clone3`. This lets glibc use `clone`,
whose flags the filter can check directly. Outside the one-use guest check,
only the exact flags for a POSIX thread pass. The signed process cannot
fork, change namespaces or choose a group there.

In 42.536 seconds the guest saw `clone3` return `ENOSYS` and the
signed process create a thread with `clone`. The last denial before
`SIGTRAP` was `getresuid` with `EPERM` (x86-64 syscall 118). The app
reported a sandbox check failure. The exact check remains unknown.

The signed runtime can now read its own real, effective and saved
user and group IDs with `getresuid` and `getresgid`. A named test checked
all six values and refused both setters. In 43.823 seconds the integrated
guest created the pipe and thread without a recorded credential denial.
The last two denials before `SIGTRAP` were `clone` and `socketpair`,
both with `EPERM`.

A 43.239-second guest sampled only those denied calls on the verified
thread. The `clone` flags were `0x10000011` (`CLONE_NEWUSER | SIGCHLD`).
The `socketpair` arguments were `1, 524293, 0` (`AF_UNIX`,
`SOCK_SEQPACKET | SOCK_CLOEXEC`, protocol 0). Both requests failed.
The trace did not establish which failure caused the exit.

Only the verified, bundled runtime can now add `SOCK_CLOEXEC` to the
private packet pair. A named check verified the flag on both ends,
exchanged a byte and checked that other flags, nonzero protocols and
descriptor transfers still fail.

Ordinary launches still refuse `clone(CLONE_NEWUSER | SIGCHLD)`. A rule for
those flags would let any thread start a separate process with capabilities
in a new user namespace. The filter cannot require that process to perform
only a sandbox check and exit. The [separate worker](#a-child-in-a-new-user-namespace)
checks inherited restrictions and the one-use rule.

The next identity check passed in 40.563 seconds. The signed process
created two packet pairs, one before the denied `clone` and one after.
The last denial before `SIGTRAP` was `setsockopt` with `EPERM` (x86-64
syscall 54). The trace recorded neither the socket nor the option.
The cause of the exit remains unknown.

With both `downloaded-proof` and `nested-proof`, only the signed guest's
startup check for this verified app can also request the one-use grant.
The launcher requires the sealed package, an XDG profile and the pinned
display. It stops if the kernel cannot install and pin the
`userns_create` hook for this group. The signed image receives no
additional arguments, tools, build listener or SSH channel.

This identity check passed in 44.400 seconds on Linux 6.18.71. The
verified thread made two successful `clone` calls and created both packet
pairs. There was no `clone` denial. The last denial before `SIGTRAP`
remained `setsockopt` with `EPERM`.

In 43.944 seconds a guest sampled only the flags of the two successful
`clone` calls and the denied socket option's level and name. The flags
were `0x3d0f00` (a POSIX thread) and `0x10000011` (`CLONE_NEWUSER | SIGCHLD`).
The option was `SOL_SOCKET` (1), `SO_PASSCRED` (16). The temporary
diagnostic read no option value or pointer and was removed.

The signed runtime can now request sender credentials on sockets it holds.
One filter rule checks the level, name and integer length together.
Other socket options and transfers of descriptors through unrelated
sockets remain blocked. In 42.452 seconds the guest saw this option
succeed. **Startup still failed.** The last denial before `SIGTRAP` was
another `clone` with `EPERM`.

In 46.130 seconds the [guest diagnostic](../services/room/examples/managed/claude/denied_clone.rs)
identified `0x1200011`, the glibc fork flags
`CLONE_CHILD_SETTID | CLONE_CHILD_CLEARTID | SIGCHLD`. On x86-64 the
guest can sample just the flags of the verified thread's first `clone`
refused with `EPERM`. Missing samples do not affect the identity check.

Only the sealed signed image in the one-use guest check gets this
additional flag combination. Its child inherits the group and syscall
filter. Neither a bare `SIGCHLD` nor another namespace flag passes.

In 44.966 seconds the guest recorded a third successful `clone` and no
further `clone` denial. **Startup still failed.** The app reported a
zygote startup failure. The last denial before `SIGTRAP` was `sendmsg`
with `EPERM` (x86-64 syscall 46). The trace did not identify the socket
or establish the cause of the exit.

The signed guest can now [exchange messages on its own private packet
pairs](PROOF_FILES.md#private-packet-pairs-in-the-signed-guest). The kernel supplies
sender credentials on request. The sender cannot supply control data.
The other launches and the separate namespace worker keep their filters.

The identity check passed in 43.631 seconds on Linux 6.18.71. The
verified thread completed `sendmsg`, created a third packet pair and set
the credential option again. **Startup still failed.** The app reported
a sandbox check and exited with `SIGTRAP`. The first 20 syscall results
did not show a successful `recvmsg` or explain the exit. A confirmation
with room for 40 results timed out after package verification, before
the loader observation, in 48.137 seconds.

The next guest followed only the verified thread and its descendants,
keeping the last 20 matching syscall results. The private pipe can report
a known sandbox source name, a bounded line number and a known error.
The identity check passed in 44.677 seconds. **Startup stopped in the
setuid sandbox helper check.** The app reported `setuid_sandbox_host.cc:162`
and exited with `SIGTRAP`. The main thread sent eight bytes. Its final
recorded `stat` returned `EPERM`. Helpers saw two `openat` refusals with
`EACCES`. The trace collected no paths.

The image identifies Chromium 156.0.8078.159. In that upstream version,
[the namespace probe](https://github.com/chromium/chromium/blob/156.0.8078.159/sandbox/linux/services/credentials.cc#L246-L291)
sets its user and group maps, drops capabilities and tries a second user
namespace. The guest permits one namespace and no map writes. That cannot
satisfy this probe. The [zygote host](https://github.com/chromium/chromium/blob/156.0.8078.159/content/browser/zygote_host/zygote_host_impl_linux.cc#L101-L119)
can then select the [setuid helper](https://github.com/chromium/chromium/blob/156.0.8078.159/sandbox/linux/suid/client/setuid_sandbox_host.cc#L146-L174).
This explains a possible fallback. It does not identify the denied files.
Keep both sandboxes and `no_new_privs` in place.

```sh
tests/queue.sh cargo test -p doma-room --features downloaded-proof,nested-proof --example managed -- --exact \
  claude::only_the_last_twenty_numeric_results_leave_the_trace \
  claude::denied_clone::only_one_complete_clone_flag_word_is_reported
tests/queue.sh cargo test -p doma-launch-proof --features build-proof --lib -- --exact \
  launch::tests::only_signed_clients_can_request_sender_credentials_and_no_other_option \
  launch::tests::signed_clients_can_read_saved_ids_but_setters_stay_blocked \
  launch::tests::signed_threads_inherit_the_filter_and_cannot_fork_or_change_groups \
  launch::tests::only_signed_display_clients_get_ordinary_pipe_flags \
  launch::startup::tests::only_fixed_categories_leave_the_private_pipe \
  launch::display::tests::only_a_display_client_can_create_the_clipboard_pipe \
  launch::tests::only_the_signed_runtime_can_half_close_its_sandbox_channel \
  launch::tests::only_signed_clients_get_private_packet_pairs_with_optional_cloexec \
  launch::tests::child_filter_cannot_signal_the_launcher_or_change_groups
tests/queue.sh cargo test -p doma-protected --features projects --lib -- --exact \
  projects::tests::only_the_pinned_build_listener_and_wayland_control_socket \
  projects::tests::only_the_verified_displays_sealed_maps_and_clipboard_writers_arrive
```

Follow the [guest rules](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest).
Build the runner and the managed example with both features for the
one-use check. Omit `nested-proof` to keep namespace creation denied. Only
with permission to run this check alone, use the same guest function and
the canonical Doma runtime for `usual_linux`. The option runs the signed
identity check in place of the two worker launches.

```sh
tests/queue.sh cargo build -p doma-small-vm
tests/queue.sh cargo build -p doma-room --features downloaded-proof,nested-proof --example managed
doma_permission_guest managed "$nft" --claude "$usual_linux"
```

### A child in a new user namespace

On 2 January 2027 the combined guest with `nested-proof` passed on
Linux 6.18.71 in 24.268 seconds, including the queue, shell, boot and
shutdown. It also ran the two project checks and both paired returns.

The [verified guest worker](../services/room/examples/managed/nested.rs)
gets the signed syscall filter with the thread flags and one extra value,
`CLONE_NEWUSER | SIGCHLD`. The filter compares all 64 bits. The launcher
checks its own executable at `/opt/proof/managed` against the host's
digest. Neither a normal image nor a downloaded package selects this
worker. It has no build or SSH channel.

The original process exited. The launcher reaped it, opened a pidfd for
the remaining member of its protected group and checked the app and owner
before and after selection. Both ID maps were empty. The child saw
unmapped IDs. The launcher still saw user and group 65533, no
supplementary groups and the original
mount, network, PID and cgroup namespaces. Only the user namespace had
changed. The child had effective capabilities there, an active syscall
filter and no new privileges.

The child could not open the ID maps, group controls, registration or
launcher's memory for writing. It could not signal the launcher, change
credentials, mount, join a namespace, use `clone3` or connect to the
private bus. The BPF rules denied both projects before selection. After
selection the child edited one while the other stayed unreadable and
unchanged. The test resolver answered every name it received. The child
got the expected address for `site.example` and NXDOMAIN for the refused
`deny.example`. Taking back network access killed the surviving child
with `SIGKILL`. Cleanup required an empty group.

The extended guest passed in 25.345 seconds. Before admitting the worker,
the launcher pinned a [BPF hook](../crates/protected/src/projects/kernel.rs)
on `userns_create`. It atomically deletes one grant for this exact group.
The parent repeated the same call and got `EACCES`. The child also failed
to repeat it. Its empty ID maps could independently prevent creation.

The compositor authenticated the live parent on the pinned display.
After it exited, the child opened a window on the inherited connection,
read the sealed keymap and received no clipboard bytes until the answer
changed to **Yes**. It then pasted and copied back to an ordinary client.
The launcher checked the child's live pidfd again before the new answer.
The compositor did not authenticate a new connection from the child.

In the first attempt the file hook denied ordinary socket I/O. The
[packet check](../services/room/examples/managed/nested/channel.rs) now
requires `EACCES` from both `read` and `write` and exchanges a byte with
`send` and `recv`. Seccomp denied control messages on the private packet
pair and the status socket. After closing the window and reusing its
descriptor number for the packet socket, BPF blocked both directions of
descriptor transfer. No signed package was launched in this check.

### Mapping the surviving child's own IDs

The [synthetic worker](../services/room/examples/managed/nested/mapping.rs)
passed the ID setup and second namespace check in 24.532 seconds on
Linux 6.18.71, including the other combined checks. Before and after
this step the child could not write any ID map. The launcher held the
child's pidfd and its first user namespace across the exchange.

The [temporary grant](../crates/protected/src/projects/mapping.rs)
pins just that task's `setgroups`, `gid_map` and `uid_map` in procfs.
Only its kernel thread ID can open them for writing. The child disabled
supplementary groups, mapped 65533 to 65533 in both maps and dropped
its capabilities. It could neither repeat the clone nor create another
namespace at this point.

The broker removed all three grants and checked both maps, the task,
the namespace, the empty group list and the capability drop. Only then
could that same thread use `unshare(CLONE_NEWUSER)` once. A held writer
failed with `EACCES`. The launcher checked the new empty maps and the
unchanged outer identity. The Wayland, file, DNS and revocation checks
passed in the second namespace.

The worker synchronizes with the broker at both steps. On the merged
commit `5a2db689d` the combined guest passed in 25.454 seconds, including
both Wayland selections, the ID maps, both sign-in returns and revocation
from either side. Chromium does not send the worker's messages.

### The signed child's own map writes

Only the sealed guest with the signed package and `nested-proof` uses
[kernel notifications](../crates/launch-proof/src/launch/notification.rs)
for the handshake. The launcher takes the listener by pidfd before exec.
The [broker](../services/room/examples/managed/claude/namespace.rs)
checks the live notification, child, parent, protected group and user
namespace at the first write-only open. It never takes a path from the
notification. The same three map inodes and thread checks apply.

Chromium also opens `/proc` as a directory to check the link count of
`self/task`. Only this thread gets that exact directory open. The rule
does not permit listing the directory or opening its children. The broker
removes all four grants before authorizing a second namespace. No normal
launch gets this listener or these permissions.

The signed identity check passed in 41.646 seconds on Linux 6.18.71.
The helper reached the write-only open and successfully called `capset`.
The next `capget` failed with `EPERM`. The app reported a fatal check
in `credentials.cc:239` and exited before a window opened. The broker
did not grant a second namespace. Chromium [checks its capabilities
after dropping them](https://github.com/chromium/chromium/blob/156.0.8078.159/sandbox/linux/services/credentials.cc#L165-L177).
The signed guest now requires a pinned `capget` hook that compares the
kernel's target task directly to the current task. The broker permits
that check only for the identified helper during the drop.

The merged guest at `203c6d628` passed the identity check in 43.822
seconds on Linux 6.18.71. The broker verified both exact ID maps and
the capability drop, then withdrew map access. The helper's `unshare`
returned zero. The first `clone` refused with `EPERM` used `0x70000011`
(`CLONE_NEWUSER | CLONE_NEWPID | CLONE_NEWNET | SIGCHLD`), consistent with
[Chromium's namespace launch](https://github.com/chromium/chromium/blob/156.0.8078.159/sandbox/linux/services/namespace_sandbox.cc#L131-L196).
Claude exited with `SIGTRAP` before opening a window. No diagnostic
category matched. The trace does not establish the cause of the exit.

Build the managed example with this feature for the same
[authorized combined check](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest).

```sh
tests/queue.sh cargo test -p doma-protected --features nested-proof --lib -- --exact \
  projects::tests::only_the_current_task_can_check_its_capability_drop \
  projects::tests::proc_anchor_allows_neither_listing_nor_opening_another_directory \
  projects::tests::only_live_private_pairs_of_the_signed_guest_exchange_messages \
  projects::tests::one_user_namespace_per_verified_group_preserves_prior_refusals \
  projects::tests::only_the_mapping_task_can_write_and_consume_its_unshare \
  projects::tests::only_the_selected_parent_gets_one_isolated_zygote \
  projects::tests::isolated_child_can_only_read_its_pinned_null_input_during_setup \
  projects::mapping::only_namespace_init_with_the_original_owner_and_filters_can_set_maps \
  projects::tests::only_the_pinned_build_listener_and_wayland_control_socket \
  projects::tests::only_the_verified_displays_sealed_maps_and_clipboard_writers_arrive \
  projects::tests::actual_programs_refuse_crossing_boundaries_and_unanswered_opens
tests/queue.sh cargo test -p doma-launch-proof --features nested-proof,push-proof --lib -- --exact \
  launch::notification::tests::only_map_candidate_opens_capset_and_unshare_wait_for_the_broker \
  launch::tests::private_packet_messages_can_use_kernel_credentials_but_not_peek \
  launch::tests::only_the_selected_signed_guest_can_request_the_probe \
  launch::tests::only_the_signed_guest_can_fork_with_glibc_and_its_child_stays_filtered \
  launch::tests::the_nested_fixture_refuses_other_clone_flags_and_ordinary_images \
  launch::tests::signed_threads_inherit_the_filter_and_cannot_fork_or_change_groups \
  launch::tests::git_needs_the_agent_and_display_and_cannot_open_another_channel \
  launch::tests::child_filter_cannot_signal_the_launcher_or_change_groups
tests/queue.sh cargo build -p doma-room --features nested-proof --example managed
doma_permission_guest managed "$nft"
```

### One isolated Chromium child

The [signed guest broker](../services/room/examples/managed/claude/namespace.rs)
now holds the probe at its successful exit. It checks the live pidfd,
the changed user namespace, empty new maps and consumption of the
`unshare` permission. Only after the probe exits can the original
verified main thread request one `clone` with exactly `0x70000011`.
The [kernel hook](../crates/protected/src/projects/kernel.rs) checks
the flags, task and syscall and consumes the grant once.

Before granting any [map writes](../crates/protected/src/projects/mapping.rs)
the broker requires a direct child in the same protected group, with
the original outer credentials, no supplementary groups, seccomp and
no new privileges. It must be PID 1 in a separate PID namespace, with
new user and network namespaces but unchanged mount and cgroup namespaces.
Only that thread can write its three pinned map files. It gets no
`/proc` directory grant. The broker removes the rules and checks both
maps and `setgroups` before allowing exec to proceed to the file hook.

At `3d73dc14c` the identity check passed in 43.448 seconds on Linux
6.18.71. The broker verified the second user namespace. A fourth
`clone` succeeded. **The isolated child's map checks were not reached.**
The main thread's `recvmsg` returned `ECONNRESET`, and the app reported
`zygote_host_impl_linux.cc:228` and exited with `SIGTRAP` before opening
a window. The trace did not identify why the connection closed.

### Standard input for the isolated child

[Chromium's child setup](https://github.com/chromium/chromium/blob/156.0.8078.159/base/process/launch_posix.cc#L368-L490)
opens `/dev/null` for input before arranging its other descriptors and
setting its ID maps. A temporary kernel rule allows only that thread to
open the pinned null device for reading. The rule ends with the map grants.
The [broker](../services/room/examples/managed/claude/namespace/setup.rs)
checks the actual source through the child's pidfd before allowing
`dup2` onto standard input. Further duplicates require packet sockets
and leave the standard descriptors alone. Replacing another slot closes
only the child's copy. The kernel still checks the actual socket on
every message, including after reuse of Wayland's descriptor number.
The only permitted `prctl` reasserts `PR_SET_NO_NEW_PRIVS` with exactly
`1, 0, 0, 0`.

The signed identity check at `f75d7770b` passed in 42.026 seconds on
Linux 6.18.71. The broker confirmed PID 1 in a new PID namespace,
separate user and network namespaces, the original outer IDs, group
and filters, and the read-only source for standard input. A helper's
`dup2` returned `EPERM`.

After dropping the restriction on what previously occupied a destination
slot, the check at `b5357ea83` passed in 42.090 seconds. The broker
confirmed the installed standard input, the exact no-new-privileges
request and both ID maps. It withdrew the temporary grants before exec.
The last 20 syscall results did not include the exec result. The main
thread's `recvmsg` returned `ECONNRESET`. **Startup still failed.**
Claude reported `zygote_host_impl_linux.cc:228` and exited with `SIGTRAP`
before opening a window. The cause of the disconnect remains unknown.

```sh
tests/queue.sh cargo test -p doma-room --features downloaded-proof,nested-proof --example managed -- --exact \
  claude::namespace::setup::the_setup_cannot_move_streams_or_change_another_process_setting
```

### The isolated child after exec

A separate 45.775-second check at `ab04c79a9` saw the isolated child's
exec succeed once. The child then died with `SIGTRAP`. The last two
observed calls were `pkey_alloc` with `EPERM` and `openat` with `EACCES`.
The trace did not identify the file or the cause of the trap.

In Chromium 156, [sandbox initialization](https://github.com/chromium/chromium/blob/156.0.8078.159/sandbox/policy/linux/sandbox_linux.cc#L178-L192)
requires a directory descriptor for `/proc` before the child can
[send its boot message](https://github.com/chromium/chromium/blob/156.0.8078.159/content/zygote/zygote_main_linux.cc#L148-L183).
The launcher now pins that directory independently. Only after revoking
the map and null-device grants does it allow the verified thread to
open the directory read-only. The kernel still denies listing it and
opening anything below it. The broker ends this grant at the next exec,
exit or end of supervision.

A diagnostic timed out before loader observation in 48.227 seconds.
The next guest reached the map checks in 42.456 seconds but lost the
listener report during shutdown. The broker now remembers normal
end-of-stream across a cancelled wait for the child. Named checks cover
both that race and a broken listener, and the file policy before, during
and after the grant.

A 42.396-second diagnostic at `5432e05d3` matched 267 file-open requests
from the verified child to their results. The child opened the V8 snapshot.
Its last open request, for `/dev/urandom`, was denied. This does not establish
what caused the trap. The child's use of the `/proc` directory and successful
startup remain unverified. The diagnostic changed no policy.

## The private display

A verified app with only the display can start a POSIX thread. The
[filter](../crates/limits/src/calls.rs) returns `ENOSYS` for `clone3`
and checks the full flags word of `clone`. It accepts only the exact
thread flags and the existing bare `SIGCHLD` fork. Threads inherit the
same restrictions. Named tests refused glibc's extra fork flags, namespace
changes, unexpected high bits and signals to another thread. The app can
also create a [nonblocking wakeup pipe](PROOF_FILES.md#descriptors-from-wayland).
These changes leave the separate rules for signed packages, build and
SSH clients, capture and sign-in callbacks intact.

For a verified XDG launch with just the display, the [launcher](../crates/launch-proof/src/launch/xdg.rs)
sets `XDG_RUNTIME_DIR` to `/run/doma-launch/runtime`. Outside the launch
this is an empty folder owned by root. The [file rules](../crates/protected/src/projects/media/runtime.rs)
pin the root of a fresh tmpfs for this group before the child starts.
Only the child's private mount namespace gets that filesystem. Its
root belongs to the app's user and primary group, with mode `0700`,
`nodev`, `nosuid` and `noexec`. Children share it for this launch.
The next launch starts empty. The owner's bus and other session sockets
stay outside it.

When Wayland sizes a cursor buffer, the filter refuses plain `fallocate`
with `EINVAL` for this launch only. Wayland can then use `ftruncate`,
which the file rules check. Returning `EOPNOTSUPP` would make glibc try
to write the file itself. Other modes and launches still get `EPERM`.

GTK 3 asks for `memfd_create` with only `MFD_CLOEXEC`. The same display
filter refuses exactly these flags with `ENOSYS`. GTK can then create a
buffer with `shm_open` and unlink it before sizing it. In the child's
mount namespace the launcher mounts the same private tmpfs at `/dev/shm`
and at the runtime folder. A missing target, a link or a directory
that does not belong to root stops the launch.
The profile worker checks both kinds of buffer, including refusal of
executable mappings and refusal to resize a file that still has a name.

```sh
tests/queue.sh cargo test -p doma-launch-proof --lib -- --exact \
  launch::tests::only_a_display_buffer_launch_gets_non_executable_close_on_exec_memfds \
  launch::tests::only_display_buffers_get_the_wayland_ftruncate_fallback \
  launch::tests::display_threads_inherit_the_filter_and_keep_only_the_bare_fork \
  launch::tests::only_signed_display_clients_get_ordinary_pipe_flags
```

The [fixture](../services/room/examples/managed/display.rs) starts the
installed Doma compositor headlessly as the test user, with an empty
environment apart from a private home and runtime directory. It uses
the system selected by root in `/run/current-system`, which can be newer
than the kernel's booted system. The compositor owns both listeners.
Before starting any other process as that user, the fixture pins both
socket nodes and supplies the compositor's pidfd to `Live::with_display`.

The launcher and child share an unconnected socket. Only the child
connects, after dropping root inside the group. The kernel then identifies
the child to the compositor. The file rules prevent the child from
opening a pidfd with `SO_PEERPIDFD`. The launcher therefore checks the
other end on its copy of the connected socket, checks both pinned
processes are alive and closes its copy. The child waits for that answer
on the private status channel before it can execute the app. A missing
or wrong answer, a timeout or a failed check stops the launch.

The [worker](../services/room/examples/managed/worker.rs) completed a
Wayland round trip and opened a one-pixel window. It read and privately
mapped the sealed XKB keymap. It could neither write to the map nor
connect to `desktop.sock`, create a Unix socket pair, create a Wayland
security context or pass descriptors over the status channel.

An ordinary client outside the group copied text. The worker received
no bytes with **Clipboard** set to **No**. After the permission service
changed the answer to **Yes**, the worker pasted the same offer without
a new connection or a gesture. It then copied text back to another
ordinary client through a pipe. This exercised the launch's clipboard
guard, the syscall filter and BPF file hooks together. The [other desktop
checks](PROOF_DESKTOP.md) still need an installed session.

## What passed

The [worker](../services/room/examples/managed/worker.rs) cannot signal
the launcher, write the registration, move itself to the root group or
read the project before selection. The launcher checks its live pidfd.
After selection the app writes the note. The launcher reads the change
and edits the same file. The app and the installed `grep` it starts see
the outside edit. Another project contains the same text, but neither
the app nor `grep` can read it. Executing a second installed tool fails
with a permission error. The app resolves the test name through NFQUEUE.
Revoking network access kills the group. Cleanup checks the exit signal
and requires the group to be empty before unpinning the file checks.

The guest runner passes the canonical paths in `DOMA_PROOF_GREP` and
`DOMA_PROOF_DENIED`, and the expected digest in `DOMA_PROOF_SHA256`.
Only the authorized disposable guest runs `managed --isolated`. Named
checks outside the guest also cover tool revocation, a one-use grant
in the generated kernel instructions and refusal to initialize over an
existing profile.

## What remains

The fresh launch still refuses any Home with hidden entries. The
[XDG cases](PROOF_WORKFLOWS.md#first-launch-in-a-populated-home) work in
a populated Home with fixture data. A real app still needs verification
that it observes the XDG paths. Real sign-ins, private files outside the
four XDG directories
and empty-folder views still need their rooms. The fixture supplies a
fixed list of tools before launch. It does not handle a new tool discovered
later, a full desktop, a browser login
or a real build and push. The [workflow checks](PROOF_WORKFLOWS.md)
and [desktop checks](PROOF_DESKTOP.md) still apply.
