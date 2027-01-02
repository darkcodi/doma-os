# Real files before replacing rooms

The second [permissions check](PERMISSIONS_WITHOUT_ROOMS.md) **passed in a
disposable guest on Linux 6.18.71**. The `projects` feature of `doma-protected`
is off by default. It installs nothing
until a trusted launcher calls `Projects::start` for a verified, empty, protected
cgroup v2. The launcher must prevent moves into or out of the group, including
creation of child groups, and close inherited file descriptors.

## How it fits

- Start before admitting the first process. The BPF LSM programs apply to the
  cgroup ID reported by the kernel. They preserve earlier refusals, including
  protected files. Links pinned in a private directory on bpffs outlive the
  broker. Once admission has stopped, `finish` checks the cgroup and requires
  an empty group before it removes the pins. A crash
  leaves the pins in place.
- The trusted picker first sends the selection to the permission service with
  `Chosen`. It must have the updated answers for that app. Only return the
  result of `Projects::pick` after success. This checks the gate and arms the
  kernel using the held inode. A selection with nested restrictions, an alias,
  an empty-folder rule or an unknown answer keeps the app in its room.
- A project allows ordinary reads or reads and changes. Every check starts
  with the actual object. Both sides of a rename need writable parents. Walks
  past the depth limit fail. An inaccessible directory gives an access error.
  The proof refuses special files, including sound and video devices, and
  conservatively refuses new links and files with multiple hard links.
- For an unanticipated read directly inside a watched directory, `file_open`
  records the opening and `FAN_OPEN_PERM` holds the caller. The broker checks
  the event descriptor against the kernel record and uses the app's `Gate`.
  Only an explicit, timely Yes permits this opening. `file_post_open` checks
  for a matching answer even if the fanotify listener disappeared. The
  one-time grant lasts until that file description is freed. The service
  handles duplicate questions and any remembered answers.
- In the [supervised launcher](../services/room/src/managed/reads.rs), only
  the trusted launcher can call `Broker::watch_reads` before admission. It
  pins a visible, owner-controlled directory below Home without following
  links or crossing mounts. No directory is watched by default. Each mark
  lasts only through supervision. Pending questions use the live Gate with
  a five-second deadline. The listener continues handling other opens and
  the picker can grant a project while the owner decides. A hidden file,
  a moved folder or a changed name cannot use the answer.
- This is an experiment with ordinary files. The broker still needs integration
  with the installed launch and picker services, a strategy for recovering
  pinned state after a crash, and rules for the app's executable, libraries
  and IPC. It cannot replace an app's private view of a folder.

## Saved projects at launch

Before admission the [supervised launcher](../services/room/src/managed/launch/remembered.rs)
reads the current answers for the verified app. It restores only named,
lasting **Read** or **Read and change** answers. A general **Yes** and an
answer that ends with the app add nothing. Restoring a grant neither asks
a question nor marks the file as used.

The launcher walks from the owner's Home on Btrfs, ext4 or tmpfs. Each
part must be visible, owned by that user and safe from changes by other
users. Links, extra mounts, special files, a change between file and
folder or a restriction inside the project keep the app in its room.
So does a global list of closed folders when restoring grants. A room
also checks aliases of those folders, which the launcher cannot yet do.

The live Gate must still allow the exact request. The kernel gets the
held object, so replacing the path after the check cannot transfer the
grant. Answers name paths across launches. Removing a named grant ends
the supervised launch even when the general folder answer is **Yes**.
The combined guest checks a saved read-only project before the picker
opens a different project for changes.

## Descriptors from Wayland

By default the group cannot receive descriptors or use anonymous pipes.
Only a [verified display launch](PROOF_DESKTOP.md) calls `Projects::display`
before admitting the app. The launcher and its syscall filter must restrict
descriptor delivery to the pinned Wayland connection. The kernel's
`file_receive` hook sees the file without the sending socket. The compositor
still decides whether to forward a paste through the app's Gate.

- The broker checks the compositor's pidfd on both sides of `getpgid`.
  The hook records the compositor's kernel credential object and removes
  it when freed. A session manager that created the listeners does not
  supply these credentials.
- A sealed keyboard map must have those opening credentials, the kernel filesystem
  of a fresh memfd, no links, read/write mode and all four seals against
  writing, shrinking, growing and further seals. Only that received file
  description gains reads and private read-only mappings. A later change
  to writable or executable fails. An unsealed memfd fails too.
  This identifies the class of file. The compositor supplies the keyboard
  data and the kernel does not parse it.
- Older Wayland clients can need a separate keyboard map per client.
  Only an XDG launch with the display alone can receive one. The same
  compositor credentials must have opened a regular, non-executable
  `O_TMPFILE` for reading and writing. It must have no links and come
  from the exact tmpfs directory pinned using both display sockets.
  In a session that directory is `/run/user/<uid>`, with both sockets
  under `doma`. The standalone guest binds `wayland-direct` in the
  runtime directory itself. This grants no access to that directory.
  The client can read this description and map it read-only, shared or
  private. It cannot resize, write or execute the map. The kernel forgets
  the grant when the last reference to the file description goes away.
- A clipboard source can receive only the write end of an anonymous pipe.
  The app can read and write the respective ends of its own pipes for paste
  or wakeups. A display-only client must use `O_CLOEXEC` at creation and
  may also set `O_NONBLOCK`. Packet and notification pipes stay blocked.
  The kernel compares the filesystem with a fresh pipe. A named FIFO,
  including one inside a writable project, cannot take its place.
- An XDG client with only its verified display can draw through a
  [shared memory buffer](../crates/protected/src/projects/kernel/media.rs).
  Its memfd must close on exec and be sealed against execution from
  creation. The kernel checks the private shmem mount, zero links, the
  file's opening credentials, access mode and execution seal. The client
  can size it with `ftruncate` and draw through a shared mapping. It
  cannot map it for execution, make that change later or use the new
  syscall to resize ordinary files. There is no new right to receive a
  descriptor. The read-only keyboard map keeps its own checks.
  A memfd without `MFD_NOEXEC_SEAL` is still refused.
- A client using `shm_open` must first remove the name with `shm_unlink`.
  Only the [private runtime filesystem](../crates/protected/src/projects/media/runtime.rs)
  of this launch can supply such a buffer. The broker creates it with
  execution forbidden and holds its root open for the life of the grant.
  The kernel checks the filesystem itself, the regular file's mode and
  link count, the opening credentials and the read/write descriptor.
  The same restrictions on resizing, shared mappings and execution apply.
  Named files keep their ordinary rules.

At `ae2fd28f4` the [combined guest](PERMISSIONS_WITHOUT_ROOMS.md#check-one-launch-from-start-to-revocation)
reopened an XDG profile, painted a shared bitmap and received the frame
callback and buffer release from the private compositor. An executable
mapping was refused.

## A private build listener

The trusted launcher can call
[`Live::with_builds`](../services/room/src/managed.rs) with a duplicate
of the private listener it supplied to
[`serve_managed`](../services/room/src/builds.rs) for that launch. The
service must run as the owner, separately from the root launcher. It
checks the peer's user and registered group before and after asking
about Cargo. The proof does not start this service automatically.

The launcher supplies the listener's absolute address in
`DOMA_ROOM_BUILDS`. Cargo's extra file calls require both this listener
and the verified Cargo tool.

## The SSH agent of Doma Keys

In a supervised proof with a matching Doma Keys service, the launcher
can call [`Live::with_ssh_agent`](../services/room/src/managed.rs) with
the SSH listener supplied by its trusted creator. The launcher sets
`SSH_AUTH_SOCK` from the listener's address, which must end in
`doma-keys/ssh`. It never looks for an agent in the owner's session.
The grant allows an SSH connection only. Doma Keys still has to
authenticate the caller and decide whether to sign.

Before admission, `Projects::channels` registers either listener or both.
The two must be distinct. The kernel compares their `SO_COOKIE` values
with the actual listener in `unix_stream_connect`. A socket bound later
at the same path cannot take its place. The broker keeps copies until
the group is empty. The application inherits neither listener and
connects from inside the group. Only after registration succeeds does
the launcher permit Unix stream creation in seccomp.

The group cannot bind Unix sockets. With a display, the launcher also
registers its empty Wayland client before the child connects. The launcher
still checks the peer before exec. Only this client can pass descriptors,
even if the app reuses its descriptor number for a build or SSH connection.

## Private packet pairs in the signed guest

A [verified signed package](PROOF_LAUNCH.md#the-signed-image-in-the-managed-guest)
can also create a connected pair with `socketpair(AF_UNIX, SOCK_SEQPACKET, 0)`.
The syscall filter rejects a standalone packet socket, datagrams and any
flags on the pair except `SOCK_CLOEXEC`. The kernel checks the group even
without either listener. A missing listener never matches a peer with a
zero cookie.

Only the sealed image in the signed guest with `nested-proof` can also
use `sendmsg` and `recvmsg` on its own private packet pairs. The
`socket_socketpair` hook records both kernel sockets for that group.
`sk_free_security` forgets each socket when it dies. The launcher's
status channel was created outside the group and has no such entry.
No sender can attach control data to a marked pair. A receiver that
asks for `SO_PASSCRED` can get the kernel's credentials for the sender.
This gives neither end a way to pass files or claim another identity.

## What passed

The [unprivileged child](../crates/protected/examples/project_files.rs)
edited a project, saved a replacement by renaming it, and made and removed
a folder and a file. It could read a second project but could not change it.
Listing a refused folder returned an access error. Links, attempts to rename
across the boundary, creation and deletion outside the grant and opening a
device all failed.

The kernel held a single read until approval, then let it finish without a
retry. The next two opens of the same file failed on refusal and timeout.
Closing a second listener with a request pending denied both that read and
the next one. The parent checked the final contents and removed the pins
after the child exited. The questions used fixed answers in this check.
The [combined check](PERMISSIONS_WITHOUT_ROOMS.md#check-one-launch-from-start-to-revocation)
uses the permission service for the project selection and two unexpected
reads. A stand-in for the question window allows one file and refuses its
sibling. An unrelated read and the picker must finish while questions wait.

In the same guest the parent [stood in for the compositor](../crates/protected/examples/project_files/display.rs)
on a private Unix connection. The first child received neither the sealed
map nor a pipe. After the first child exited, the broker enabled the display
for a second child. It read and mapped the sealed map, failed to write or
make the mapping writable and transferred clipboard bytes both ways. The
kernel withheld an owner's file, a device, a socket, an unsealed memfd,
a pipe reader and a named FIFO writer. This guest did not run a compositor
or the launcher's syscall filter together with the file hooks.

The guest rejected two copies of one listener for the two services.
It moved the registered build and SSH listeners and bound replacements
at both old paths. The child exchanged bytes with both originals,
failed to connect to either replacement or a third socket for secrets,
and could not create a Unix datagram socket. Both streams refused
descriptor transfer in both directions, including a clipboard pipe
writer. This check used private fixtures without Cargo, a build server
or real SSH keys.

## Running the check

The named checks in `crates/protected/src/projects/tests.rs` execute the
generated instructions on made-up objects and check picker and timeout rules.
They cannot establish kernel acceptance, hook order or listener failure.

With permission, run [the files guest](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest).
Its harness sets `DOMA_TEST_VM` inside the machine and mounts cgroup v2 and
bpffs. The kernel needs BTF, BPF LSM and fanotify permission events. The test
creates its own group and home there. A missing facility fails the check.
