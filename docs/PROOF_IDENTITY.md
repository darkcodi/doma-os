# Who is asking, from the first instruction

The [first check](PERMISSIONS_WITHOUT_ROOMS.md) is **open**. The experiment is in
[`crates/launch-proof`](../crates/launch-proof/). Nothing in a normal session starts it.

## What runs

A single-threaded root launcher takes the two executables and their expected
SHA-256 values from the test operator. It checks ownership along the path, opens
each file once, compares the digest and executes by that same descriptor.
Before `clone3(CLONE_INTO_CGROUP | CLONE_PIDFD)` it creates a group below
`/sys/fs/cgroup/doma-managed` and records its kernel ID, user and app below
`/run/doma-launch`. Neither location is delegated to the user.

The child loses root, supplementary groups, inherited descriptors and the
launcher's environment. Landlock and a syscall allowlist apply before exec and
to every descendant. **Other programs** must already allow the proof tool.
An undecided tool stays blocked. The kernel limits execution to the image,
the approved tool and their ELF loaders. In-process code and code run through
a loader have the same limits. The proof permits reading libraries from the
Nix store and gives no access to the owner's files or session.

A small Rust library in each Electron executable runs before its main function.
It asks a single service for the microphone, a fixed HTTPS link in Firefox and
control of the browser. The first app must get yes for the microphone and the
second no. Both may open the link and neither may control Firefox. These are
permission decisions only. No browser or sound hardware is opened.

The kernel attaches a pidfd to every datagram. The service looks up the live
process in its own namespaces and compares its group and user with the protected
record. An app cannot supply a name, group or PID. For other services,
[`registered`](../crates/launch-proof/src/lib.rs) takes a kernel peer pidfd.
Only `Ok(None)` means outside the managed groups. Errors must stop the request.

Each probe checks that it cannot signal the other process, write its registration
or change groups, and that a forbidden program fails at exec. It forks an
approved tool and exits. The launcher reaps precisely that parent by pidfd
before letting the surviving tool repeat the checks through the same service.
Timeouts, missing checks and wrong answers fail the experiment.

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
executable such as the real `false` as the denied program, and two actual
Electron package ELFs with trusted digests. Run the following as root on that
fixture, with its own installed paths and values.

```sh
/opt/proof/before "$uid" "$gid" /opt/proof/libfirst_access.so "$denied" \
  "$first" "$first_sha256" "$second" "$second_sha256"
```

Success requires exit status zero and the line about two opposite answers.
Keep rooms until the privileged experiment and the other checks have passed.
This proves only early attribution and inheritance for the selected images.
Normal Electron startup, runtime questions, protection after a launcher crash,
and real desktop services still need integration tests.
