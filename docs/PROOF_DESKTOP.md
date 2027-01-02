# Desktop access for a verified launch

The [desktop checks](PERMISSIONS_WITHOUT_ROOMS.md) are **open**. No normal
session starts this experiment. Keep the app in its room until all the
following checks work together on a disposable desktop.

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
  because it forwards only a numeric PID. The root launcher runs
  [`managed_clipboard`](../services/room/src/wayland.rs) with the desktop
  socket, verified identity and that launch's Gate. End the task with
  the last member of the group.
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
