# Desktop access for a verified launch

The [desktop checks](PERMISSIONS_WITHOUT_ROOMS.md) are **open**. No normal
session starts this experiment. Keep the app in its room until all the
following checks work together on a disposable desktop.

## Direct Wayland

The trusted launcher can now call
[`Live::with_display`](../services/room/src/managed/desktop.rs) before
`run` or `run_pair`. The trusted session must supply the compositor's
pidfd, the session manager's pidfd if it created the listeners, and
`O_PATH` handles pinned at bind time for `wayland-direct` and
`desktop.sock`. Neither the app nor its environment supplies a path.
The [launcher](../crates/launch-proof/src/launch/display.rs) checks the
installed programs and owner. It checks both connections against the
live listener creator, which can differ from the process accepting them.

The launcher registers the clipboard guard with that launch's Gate and
waits for a reply on the same control connection before starting work.
Losing the control connection, compositor or listener creator ends the
supervised run. Only the child connects to Wayland, after entering the
protected group and dropping root. The app receives `WAYLAND_SOCKET`.
It can use `sendmsg` and `recvmsg` on that descriptor number and cannot
create a Unix socket. For a paste the child can use `pipe2(O_CLOEXEC)`
and give Wayland the write end. The worker's status channel uses sequenced
packets so it cannot send datagrams to other services.

Named tests exercised a replaced socket path, a wrong listener, a dead
compositor, the worker's messages on standard input and the clipboard
guard on a private connection. Two further checks passed with Doma's
installed compositor running headlessly on private listeners. The first
got a sync reply over the direct socket. In the [second check](../crates/launch-proof/src/launch/display/tests/transfer.rs),
three child processes opened one-pixel windows under the launcher's syscall
filter. Each read the XKB keyboard map and mapped it privately for reading.
It was an unlinked `O_RDWR` memfd sealed against writing, growing, shrinking
and further changes to its seals. This needs `wl_keyboard` version 7 or
newer. An older client's unsealed temporary file is outside this check.

One app copied text. A second app without permission received no bytes.
Another connection of the first app pasted the text through an anonymous
pipe. The source received only its write end. None of the clients could
connect to `desktop.sock`, create a Unix socket pair, pass descriptors on
the status channel or create another Wayland security context.

The test uses private Wayland security contexts for the two app IDs.
It starts the filter in each test process before Wayland dispatch. It does
not combine a [verified group](PROOF_IDENTITY.md), the launch's clipboard
Gate and the [kernel file rules](PROOF_FILES.md). A full graphical app,
primary selection and pasting after a gesture still need that check.

To run just the transfer, use the [returned test program](TESTING.md#remote-rust-builds).
Set `test_program` to the executable reported for `doma_launch_proof`.

```sh
tests/queue.sh cargo test -p doma-launch-proof --lib --no-run --message-format=json
tests/queue.sh timeout 45 "$test_program" --ignored --exact \
  launch::display::tests::transfer::keymap_and_clipboard_under_the_child_filter
```

## What the launcher has to provide

Use the [protected group and registration](PROOF_IDENTITY.md) before
allowing any app code to run. The compositor, proxy, portal, broker and
PipeWire must see the same PID, mount and cgroup namespaces. Keep the
protected group root visible for the whole session. The bus must supply
the original process handle in `GetConnectionCredentials` (`ProcessFD`).
The portal rejects missing handles while the managed hierarchy exists.

- Give the app the direct Wayland app socket. The compositor checks the
  connecting process by pidfd, rejects the private desktop socket and
  applies the existing paste rules. The app proxy refuses managed clients
  because it forwards only a numeric PID. Keep the supervised run alive
  until the last member of the group exits.
- Bind [`picker::socket(group)`](../crates/launch-proof/src/picker.rs) as
  root under the protected registration directory. Allow the session user
  to connect. For each connection call `picker::serve` with the trusted
  portal's independently pinned pidfd, a live member's pidfd and the
  verified identity. Its callback must pass the same path and access to
  [`Projects::pick`](PROOF_FILES.md) with the launch's up-to-date Gate.
  The portal requires Chosen, the launcher's reply and the separate
  protected-file guard. Refusal withholds all URIs. Earlier accepted
  rules in a multi-file selection are not rolled back.
- Run [`sound::managed`](../services/room/src/sound/managed.rs) with a
  fresh native PipeWire listener, verified identity, Gate and answers
  from the same launch. Hold the result for the life of the group. Use
  the existing WirePlumber room rule, which starts with no permissions.
  PipeWire must provide its security context and the kernel peer PID.
  The listener is for capture. It does not provide PulseAudio playback.
- Block other routes, including ordinary PulseAudio and PipeWire sockets,
  direct device nodes, inherited descriptors and unauthorized descriptors
  returned through shared services. Verify the frontend's own remembered
  camera grants and the lifetime of any PipeWire connection it hands out.
  A camera question alone cannot enforce those grants.

## What to try

Start two verified apps with opposite answers. Give both the same
desktop ID in their requests and try each other's capture socket and
screen session. Check clipboard and primary selection after a paste and
without a gesture. Check screen capture, microphone and camera before and
after a one-time answer, revocation and service loss. Repeat from a child
after the parent exits. Stop the project broker and verify no path comes
back. Try picking a refused file and a read-only project.

The named tests cover the protocol, caller checks and device decisions,
and opening and closing a security context on a private PipeWire server.
They do not exercise a privileged managed launch, live hardware, PID reuse
during PipeWire delivery or loss of a broker during recording. The existing
room recording test also needs a build environment where Bubblewrap can
change mount propagation.
