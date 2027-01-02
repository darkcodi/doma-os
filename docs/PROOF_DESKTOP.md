# Desktop access for a verified launch

The [desktop checks](PERMISSIONS_WITHOUT_ROOMS.md) are **open**. No normal
session starts this experiment. Keep the app in its room until all the
following checks work together on a disposable desktop.

## The signed-in owner

The [experimental launcher](../services/room/src/managed/login.rs) can
take an independently held session manager pidfd with
`Login::from_session`. On a dedicated connection from the manager,
`Login::from_control` takes the original pidfd and credentials from the
kernel. Neither method takes a process number, account or path from
the app. This adds no listener to the desktop.

The manager must be an installed copy started by the sign-in, outside
the managed groups. Its user and primary group must match the one
[account](../services/room/src/managed/login/account.rs) that agrees
with both the name and number in `/etc/doma/system.json`. The home and
primary group come from `/etc/passwd`. The launcher checks the ownership
of both files, the links to them and the home folder.

Inside `network::Installed::during`, call `Login::run_installed` on the
session's network. The request names only the desktop ID. The launcher
assigns a group slot and checks XDG support and installation history
against the executable pinned by the guard. It collects the display
handles and keeps the manager's original pidfd under watch through the
first-start question and the [supervised run](../services/room/src/managed/start/session.rs).

Named tests used a made-up sign-in and accounts, a private Unix
connection and a child that exited during a wait. A real login remains
untested.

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

For a fresh local login the root broker can call
[`Live::with_session_display`](../services/room/src/managed/desktop.rs)
with the login manager's independently obtained pidfd. The
[session manager](../services/session-manager/src/sockets.rs) pins both
nodes when binding them. It keeps the compositor's original pidfd and
the kernel cookies of the listeners it inherited. It answers only while
that compositor is ready, with the proxy in the installed plan and the
direct app socket still in place. A replacement, a broken listener or
handover to another session manager leaves the app in its room.

The [exchange](../crates/who/src/display.rs) uses one packet on an abstract
Unix socket. The session sends only to a live root peer. The broker checks
the peer pidfd, credentials, login chain and installed programs. It checks
each pin against `SIOCUNIXFILE` on the corresponding listener and closes
both listener copies immediately. This needs `CAP_NET_ADMIN` in the
listener's network namespace. No service gets new privileges.

**Collect the pins in the session's network namespace.** A broker that
will change networks can call `Live::session_display(manager, owner)`
there first. In the new namespace use `pins.attach(live, group)` once.
Only the two pidfds and two socket nodes travel with it. No app controls
the address or can request a launch here.

Named tests covered a denied peer, wrong credentials and pidfd, a short
reply, a dead compositor, carried and repaired sockets, swapped listeners
and close-on-exec. With root only inside private user and network
namespaces, a fixture transferred real descriptors, checked the kernel's
socket files, changed network namespace and connected to both pinned
nodes. It did not exercise a signed-in session or the full broker launch.
To repeat that check, use the [returned test program](TESTING.md#remote-rust-builds)
for `doma_room` as `test_program`.

```sh
tests/queue.sh cargo test -p doma-room --features managed-proof --lib --no-run --message-format=json
tests/queue.sh timeout 20 unshare --user --map-root-user --net "$test_program" --ignored --exact \
  managed::desktop::tests::the_verified_nodes_work_in_another_network_namespace
```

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
four child processes opened one-pixel windows under the launcher's syscall
filter. Each read the XKB keyboard map and mapped it privately for reading.
It was an unlinked `O_RDWR` memfd sealed against writing, growing, shrinking
and further changes to its seals. This needs `wl_keyboard` version 7 or
newer. An older client's unsealed temporary file is outside this check.

One app put different texts on the clipboard and in the primary selection.
A second app received no bytes from either offer. The private screen
sent **Ctrl+V** to its focused window. The window received **V** while
**Ctrl** was down and pasted both texts from the original offers.
A third app still got no bytes. Another
connection of the first app could read both of its own texts. Each transfer
used a separate anonymous pipe. The source received only its write end.
None of the clients could
connect to `desktop.sock`, create a Unix socket pair, pass descriptors on
the status channel or create another Wayland security context.

The unprivileged transfer test uses private Wayland security contexts
for the three app IDs. It starts the filter before Wayland dispatch.
Only the test driver holds a connection to the screen's input socket.
It removes the socket name before starting the compositor and clients.

The [combined guest](PROOF_LAUNCH.md#the-private-display) also passed
with the real compositor identifying a [verified group](PROOF_IDENTITY.md),
the launch’s clipboard Gate and the [kernel file rules](PROOF_FILES.md)
together. On both a fresh home and a made-up XDG profile the worker
read the sealed keymap, got no clipboard bytes under **No**, pasted
the same offer under **Yes** and copied text back. The shared window
helper now checks the primary selection as well.

The [profile reopen check](../services/room/examples/managed/profile/first.rs)
also draws a 64 by 40 bitmap through `wl_shm`. The worker fixes the size
of a private memory file, draws two contrasting halves through a shared
mapping and checks that it cannot map the buffer for execution. It sends
the buffer to the private compositor over its pinned display connection.
The check requires keyboard focus, a sealed keymap, a frame callback and
the compositor's release of the buffer.

At `23552edde` on Linux 6.18.71 the worker also bound a second `wl_seat`
at version 5, as GTK 3 does. It read the compositor's per-client, unnamed
XKB file and mapped it with `MAP_SHARED` for reading. The kernel refused
writes, resizing, writable and executable mappings, and attempts to add
either right to the read-only mapping. A [separate guest](PROOF_WORKFLOWS.md#an-installed-gtk-app-on-a-private-screen)
opened galculator twice. Neither check compared screenshots.

The [fresh-home case](../services/room/examples/managed/kernel.rs) passed
**Ctrl+V** and its expiry inside the group at `87e414ba6`. Only the driver
connected to the private screen as the guest user. It removed the socket
name before starting the compositor or either client. With **Clipboard**
set to **No**, the focused worker got two empty pipes. One **Ctrl+V** let
it read both offers. The [compositor](../compositor/src/protocols/paste.rs)
allows multiple reads for two seconds to accommodate different formats.
The source stayed connected. After those two seconds the same worker
got two empty pipes again. Changing the answer to **Yes** let it read
both original texts again. A full graphical app still needs a check.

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
- Call [`Live::with_capture`](../services/room/src/managed/capture.rs)
  with the group, the owner's group ID, the test server's absolute
  `pipewire-0` path and a fresh listener named `capture`. Use
  the existing WirePlumber room rule, which starts with no permissions.
  The broker pins the app with `SO_PEERPIDFD` at accept, checks the live
  registration again on permission changes and watches the pidfd for
  exit. Each connection gets its own PipeWire security context. The guard
  checks the broker's kernel PID, engine, app, group and listener cookie
  before admitting the native client. It reads the context from the bound
  client because the registry announcement omits those details.
  The listener is for capture. It does not provide PulseAudio playback.
- Block other routes, including ordinary PulseAudio and PipeWire sockets,
  direct device nodes, inherited descriptors and unauthorized descriptors
  returned through shared services. Verify the frontend's own remembered
  camera grants and the lifetime of any PipeWire connection it hands out.
  A camera question alone cannot enforce those grants.

## Keeping the portal open

The launcher pins one portal for the file picker. Without a hold, that
portal can exit after thirty seconds without a question and end the app.
The owner's installed `doma-room` calls [`HoldForLaunch`](../services/portal/src/service/settings/launch.rs)
on `os.doma.Pointers1` over a dedicated connection. The portal checks the
bus credentials, executable and original process handle. A managed app
cannot take a hold. The call grants no access to files or other services.

The portal counts each connection once. Losing the connection, the
launcher process or the portal's bus name ends the hold. When the last
hold and other requests are gone, the usual idle timeout starts again.

## Sharing a screen

The [portal](../services/portal/src/service/screencast/managed.rs) keeps the
original caller's pidfd from session creation. The request and session
must belong to the same bus connection. Losing that connection, the
frontend, the process or its launch record ends the session, even with
the picker open. Before the first picture goes out, every selected
source must be ready and the original permission service must still
allow sharing. A one-time choice works under **Ask**. Changing **Yes**
to **Ask** ends a recording that relied on **Yes**.

Named checks used a private bus, a child process and a temporary record.
They covered service replacement, withdrawal, exit and record changes.
Separate checks used a private compositor and PipeWire. The full path
from a managed desktop app through the real frontend still needs a check.

## The capture listener

After subscribing and checking the answers, the launcher starts
[`sound::managed`](../services/room/src/sound/managed.rs) on a separate
thread that drops root and supplementary groups first. The verified
identity, Gate and answers come from this launch. The child must use
the same group ID. The launcher waits for the relay before admitting
the child. Stopping the relay ends supervision. Ending supervision
shuts down the pinned listener and stops the active relays.

The launcher sets `PIPEWIRE_REMOTE` to the listener's absolute path.
The [kernel](../crates/protected/src/projects/kernel.rs) compares the
listener's socket cookie for every connection. Substituting a different
listener at that path gives no access. The build, SSH and capture
listeners must all be distinct. A capture listener on its own gives
no tool permissions or access to the regular PipeWire server.

An ordinary capture listener permits registry messages only. For a
native stream, the trusted launcher also supplies a live pidfd for its
private PipeWire daemon. It checks the daemon's installed executable
and owner, and gives the worker one unconnected client socket. The
worker connects under the same listener and group checks as before.
It can also have a pinned Wayland connection. Native capture still
excludes build, SSH, a sign-in callback and a signed package.

Only the inherited PipeWire and Wayland socket numbers get `sendmsg`
and `recvmsg`. For control data, the kernel matches the actual system
call argument to the socket cookie. Swapping the numbers fails. The
file hook reads the argument of the same call on the same thread. Only
Wayland can deliver a clipboard writer or the compositor's sealed,
read-only keymap. The keymap still requires a private mapping, and
cannot gain write access through `mprotect`. PipeWire cannot receive
control data from the app.

The [file checks](../crates/protected/src/projects/kernel/media.rs)
use the credentials that opened each file and the actual kernel file
type. The private daemon can supply eventfds and unlinked buffers on
the kernel's shmem mount. Buffers must be sealed against changes of
size and seals before receipt and mapping. They can be mapped shared
for reading and writing, never for execution. There is no new permission
to open files by name. The client can create local events and its own
non-executable buffers for PipeWire.

## Private PipeWire check

The [capture tests](../services/room/src/sound/tests/capture.rs) use
a private PipeWire server and WirePlumber, a tone and a video test
pattern. A stand-in supplies the protected launch registration. Two
launches with the same app name saw opposite sources. A live recording
ended when the microphone was turned off, when a grant changed after
the group stopped matching, when the answers stopped and when the
broker task was dropped. A fresh connection could record again after
the microphone was turned back on. Neither loss of the answers nor
dropping the broker left the app listener open.

The broker holds both ends of each relay and allows up to eight native
connections per launch. Losing either grant disconnects that connection,
including any other stream sharing it. The app must reconnect. The proof
only exposes sources created by the server. It hides default-device
metadata and sources exported by clients, even ones claiming a device
ID. Real hardware exported by a session manager needs a way to verify
that manager and the device before it can be exposed.

## What to try

Start two verified apps with opposite answers. Give both the same
desktop ID in their requests and try each other's capture socket and
screen session. Check clipboard and primary selection after a paste and
without a gesture. Check screen capture, microphone and camera before and
after a one-time answer, revocation and service loss. Repeat from a child
after the parent exits. Stop the project broker and verify no path comes
back. Try picking a refused file and a read-only project.

Live hardware, inherited capture sockets after peer exit
and abrupt broker process death remain untested. The existing room
recording test also needs a build environment where Bubblewrap can
change mount propagation.

## Capture in a verified guest

The optional [capture case](../services/room/examples/managed/capture.rs)
starts a private PipeWire server and WirePlumber as the guest user.
The only devices are a tone, a test pattern and a synthetic speaker.

**Passed on Linux 6.18.71 in 10.654 seconds**, including the Nix shell,
boot and shutdown. The guest launched the same verified worker twice
with fresh protected registrations and opposite microphone and camera
answers. The first saw only the tone and recorded non-silent audio.
The second saw only the test pattern and received an RGB frame.
Both were refused direct access to the ordinary server. With each
stream open, withdrawing its grant killed the worker.

Each worker also used the installed headless compositor. It opened a
focused Wayland window, committed a single-pixel buffer and mapped its
sealed keymap. It tried a refused paste, then retried the same offer
after the clipboard answer changed while its media stream was open.
An ordinary client read both the clipboard and primary selection back
from the worker. Under the guest user's real `HOME`, each worker used
its existing XDG folders, login file and private machine ID. It could
neither read nor change another app's login. Both logins were fixtures.

The [registry reader](../services/room/examples/managed/capture/client.rs)
waits for the reply to its own synchronization request. A separate
[native stream](../services/room/examples/managed/capture/stream.rs)
checks the contents of the negotiated buffers. All data comes from
the guest's synthetic sources. No physical device is involved.

Build the [managed example and runner](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
first. With permission for this single identity guest, run it alone.

```sh
doma_permission_guest managed "$nft" --capture
```
