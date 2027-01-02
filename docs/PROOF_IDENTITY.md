# Who is asking, from the first instruction

The [first check](PERMISSIONS_WITHOUT_ROOMS.md) **passed in a disposable VM**
on 2 January 2027. On Linux 6.18.71, Signal's `app.asar` and Electron's
`default_app.asar` shared one Electron executable. The launcher rejected a
wrong digest. With the correct digests the two apps got opposite microphone
answers from the same service, and their tools kept those answers after the
parents exited. Nothing in a normal session starts this
[experiment](../crates/launch-proof/).

## What runs

A single-threaded root launcher takes one Electron executable, two different
app archives and three trusted SHA-256 values from the test operator. It checks
ownership along every path and verifies all three files before either launch.
It refuses a mismatched digest or two copies of the same app. Each archive's
digest identifies its test policy. Both launches execute the same verified
Electron descriptor with the corresponding archive as the sole argument.
Before `clone3(CLONE_INTO_CGROUP | CLONE_PIDFD)` it creates a group below
`/sys/fs/cgroup/doma-managed` and records its kernel ID, user and app below
`/run/doma-launch`. Neither location is delegated to the user.

The child loses root, supplementary groups, unrelated descriptors and the
launcher's environment. Landlock and a syscall allowlist apply before exec and
to every descendant. **Other programs** must already allow the proof tool.
An undecided tool stays blocked. The kernel limits execution to the image,
the approved tool and their ELF loaders. In-process code and code run through
a loader have the same limits. The proof permits reading libraries from the
Nix store and gives no access to the owner's files or session.

A small Rust library runs in each Electron process before its main function.
It opens the archive in Electron's argument list and checks its device and
inode against the descriptor the launcher verified. It closes both descriptors
and asks a single service for the microphone, a fixed HTTPS link in Firefox and
control of the browser. The first app must get yes for the microphone and the
second no. Both may open the link and neither may control Firefox. These are
permission decisions only. No browser or sound hardware is opened.

The kernel attaches a pidfd to every datagram. The service looks up the live
process in its own namespaces and compares its group and user with the protected
record. An app cannot supply a name, group or PID. For other services,
[`registered`](../crates/launch-proof/src/lib.rs) takes a kernel peer pidfd.
Only `Ok(None)` means outside the managed groups. Errors must stop the request.

While the managed hierarchy exists, the [permission service](../services/permissions/src/caller.rs)
requires the bus's original `ProcessFD` and a matching `ProcessID`. An app
or its tools cannot act as Control Panel, Explorer, the portal or a room,
even when they run the real program. The service checks that the same
process and executable are still there after waiting. It checks the room
again before restoring a saved run. Older buses work without this hierarchy.

Each probe checks that it cannot signal the other process, write its registration
or change groups, and that a forbidden program fails at exec. It forks an
approved tool and exits. The launcher reaps precisely that parent by pidfd
before letting the surviving tool repeat the checks through the same service.
Timeouts, missing checks and wrong answers fail the experiment.

## When the app exits before a tool

The trusted launcher calls [`Broker::wait_for_exit`](../services/room/src/managed/exit.rs)
inside the supervised run. It collects the original process by pidfd and
keeps its exit status. While another member remains, the launcher waits
for changes on the same open `cgroup.events` file that it reads. The file
rules, network, permission checks and profile lock stay in place until
the kernel reports `populated 0`. Revocation or loss of the service can
still end the group during either wait.

In the [combined guest](../services/room/examples/managed/profile/first.rs),
the first worker forks and exits. Its child waits for the launcher to
collect the parent and check the lock. Only then can the child save the
private XDG settings. The guest adopts the child to check its exit status,
then reopens the profile with a worker that starts no children.

## When the launcher dies

Before admitting any process, the launcher starts a separate
[watch](../crates/launch-proof/src/group/watch.rs) for the new group.
It runs the same executable again with an empty environment and only
three open descriptors. These are the group's `cgroup.kill`, the read-only
registration and a private socket. The kernel supplies the launcher's
pidfd over that socket. The watch checks the parent, both files and the
group ID before reporting that it is ready. Failure stops the launch.

The watch sleeps until the launcher exits or asks it to stop. Either event
ends just that group through the open descriptor. The watch waits for
`cgroup.events` to report no members and checks the paths again before
removing the group and registration. The launcher reaps the watch on a
normal exit. A crash leaves the kernel's file rules pinned. The watch
never removes them. An app exiting while its launcher lives still leaves
its tools running.

The [combined guest](../services/room/examples/managed/lifetime.rs)
kills a second launcher while the first verified worker is waiting.
It checks the watch's descriptors and environment, the death of the
second launcher's worker and the removal of its registration and group.
The first worker must keep its identity and finish its other checks.

## Running the check

Build only these two examples through the configured Doma build server.

```sh
tests/queue.sh cargo build -p doma-launch-proof --examples
```

Use a disposable isolated Doma test machine with its own PID and cgroup roots.
It needs a writable cgroup v2 hierarchy, Landlock ABI 6, seccomp and
`SO_PASSPIDFD`. Do not run it on a working desktop. Install
`target/debug/examples/before` and `target/debug/examples/libfirst_access.so`
as root-owned files in a root-controlled directory. Use canonical paths without
symlinks or spaces. Supply a disposable non-root test account, an ordinary
executable such as the real `false` as the denied program, the Electron ELF
and two installed apps, such as Signal's `app.asar` and Electron's
`default_app.asar`. Run the following as root on that fixture, with its own
installed paths and digests from a trusted copy outside the test.

```sh
/opt/proof/before "$uid" "$gid" /opt/proof/libfirst_access.so "$denied" \
  "$electron" "$electron_sha256" "$first_asar" "$first_sha256" \
  "$second_asar" "$second_sha256"
```

First give the first archive the second archive's digest.
The launcher must refuse them with `wrong package`. With the correct paths,
success requires exit status zero and the line about two opposite answers.
Keep rooms until the privileged experiment and the other checks have passed.
This checks attribution and inheritance before either app's own code runs.
Normal Electron startup, runtime questions and real desktop services still
need integration tests.
