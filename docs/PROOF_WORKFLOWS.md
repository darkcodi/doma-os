# Sign-in and a project across a change of home

The last [checks before removing rooms](PERMISSIONS_WITHOUT_ROOMS.md) are
**open**. The feature `workflow-proof` of `doma-room` enables the checks below.
It never selects how an app starts.

## The launcher's connection to the owner's bus

The [owner bus check](../services/room/examples/managed/owner_bus.rs)
passed at `f2175c0f1` on Linux 6.18.71 in 6.499 seconds. The default
managed check also passed. The owner bus check starts a private
`dbus-daemon`, the compiled permission service and the
compiled portal under a temporary guest account. Only the guest has the
links in `/run/booted-system/sw/bin`. Its root driver runs as `doma-room`
through a hard link to the managed example. It starts the same
unprivileged client as the launcher. Root never connects to the bus.

The check verified that the client and the permission service had
different process IDs. With saved answers for the verified test image,
the client got **Start**, **Yes** for **Internet** and **No** for
**Microphone**. Stopping the permission service ended supervision and
the earlier **Yes** stopped working. The original portal stayed alive.
No window opened and no app, network or installed session was needed.

Use the [guest rules and helper](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest).
Build all four programs in the same target folder. Only the last command
starts a guest and needs explicit permission.

```sh
tests/queue.sh cargo build -p doma-small-vm -p doma-permission-service -p doma-portal
tests/queue.sh cargo build -p doma-room --features managed-proof --example managed
doma_permission_guest managed "$nft" --owner-bus
```

## Keep the old profile

After [identifying the launch](PROOF_IDENTITY.md), hold the app stopped. Use
the owner's rights, an open descriptor for Home and the permission service's
answers. [Profile staging](../services/room/src/workflow/profile.rs) pins the
existing private directories and machine ID. The app ID stays the same, including
for the Secret portal. No password, key or profile is copied. Dropping the
descriptors leaves both homes as they were.

Read-only staging requires all four private XDG directories. An
[ordinary room](../crates/room-files/src/fs.rs) creates `.config`,
`.cache` and `.local`. An app may never have used `.local/share` or
`.local/state`. Only a [verified XDG launch](#a-checked-xdg-launch)
can create those missing directories. It checks the whole existing
profile and machine ID under the exclusive lock first. It creates each
directory with mode `0700` through the held private `.local` descriptor.
If a name has appeared in the meantime, it stops. An interruption can
leave an empty directory. No existing entry is removed or replaced.

Config, cache, data and state are pinned separately. A conflicting
top-level entry in the owner's corresponding
directory, another kind of private data such as `~/.mozilla`, an **Empty
folder** rule or old contents of a substitute folder keep the app in its
room. So does an error. Each file must be checked separately. A descriptor
for one file gives no right to its neighbours. Links, extra mounts and
multiply linked files fail this check, even deep in a folder. Every entry must
belong to the owner. Group or public write access, set-ID bits, a special file
or a tree too deep for the kernel check also keep the app in its room.

Staging cannot prove that an app observes XDG settings or that a new launch
can decrypt its old session. Keep its room until both have been checked and
the kernel protects its files and the owner's hidden files from other apps.
Never merge the two profiles to resolve a conflict.

## The same app key after reopening

The [Secret portal](../services/portal/src/service/secret.rs) accepts only
the desktop portal frontend. The original caller's room or verified launch
selects the app ID for the existing `RoomKey` request to Doma Keys. A new
launch of the same app gets the same 64 bytes. The launch group identifies
who may receive them now. A different app has its own key.

For a managed caller the portal checks the held pidfd against the same app
and group before and after asking Doma Keys and again before each write
attempt. It accepts only the writing end of an anonymous pipe. The request
owns the pipe and writes the whole key at once. Cancellation or a timeout
closes it even if the lookup is still running. The lookup has 25 seconds,
including the wait for sign-in, and the pipe has five.

The checks use a private Doma Keys fixture and stand-ins for live launch
registrations. A separate private bus check covers an ordinary room and
refuses a direct request. A managed app using the real desktop frontend
and reopening an old signed-in session remains untested.

## One writer during a change of home

The [ordinary launcher](../services/room/src/run.rs) takes a shared lock on
`~/.local/share/doma/rooms/<app>` before even the guard's test in the app's
home. Other ordinary rooms can share it. A second start in the same session
still joins its room. The [verified launcher](../services/room/src/managed/launch.rs)
needs the exclusive lock on that directory before inspecting its contents.
For a new profile the lock moves with the staging directory when the rename
succeeds. If a room created the destination first, the rename fails.

Neither launcher waits for a lock. A conflict or a lock error stops the
attempt. The ordinary supervisor holds its descriptor until the room ends.
The verified broker holds its descriptor through the empty group check,
even if the first process has exited. Neither app inherits the descriptor
across execution. Closing it releases the lock without leaving a lock file.

This coordinates launches through these versions of both programs. The lock
is advisory. An older launcher, an outside writer or a process left behind
by a crashed supervisor might still have access. Keep the room when the
trusted launcher cannot rule those out.

## First launch in a populated Home

Only a trusted launcher that knows the exact image is newly installed and
uses XDG may request [FirstXdg](../services/room/src/managed/launch.rs).
Before Start it checks the permission service for **any** earlier record,
including old answers and apps from before isolation. This one-use check
binds the image, the launcher's bus connection and the service's unique
name. An earlier record stops a request for a new profile. The ordinary first-start
decision and live checks still apply. A missing file never proves an app
is new.

An [owner thread](../services/room/src/workflow/profile/first.rs) builds
empty private directories and a random machine ID under the pinned rooms
folder. After inspection a single rename publishes the profile only if its
name is still free. Even an empty or broken profile blocks creation. No
owner file, login or answer is copied or replaced. An interruption can leave
a hidden staging folder, which no launch adopts. Subsequent starts use
the ordinary existing-profile checks above.

The [profile worker](../services/room/examples/managed/profile/first.rs)
now uses the same supervised launch as the installed entry after the
driver verifies its fixed image. Each visit calls `Start` on a dedicated
connection. Its first window answers **No** in every row and closes before
the second visit. Only the disposable driver acts as its own portal.

The worker creates a file in its private `XDG_RUNTIME_DIR`. Its child
must still read the file after the worker exits. While the child waits,
the launcher checks the temporary filesystem in the child's mount
namespace. It must have `nodev`, `nosuid` and `noexec` set. The folder
belongs to the guest user with mode `0700`. The same path stays empty
in the launcher's namespace. Reopening must let the worker create the
same name afresh while keeping the saved profile.

At `7afea76e7` the combined guest passed this lifetime check on Linux
6.18.71. The compositor also acknowledged the worker's shared bitmap
frame and released its buffer.

For a verified XDG launch with only the display, the worker can create a
settings folder and replace a file by renaming a temporary file over it.
The [file rules](PROOF_FILES.md#how-it-fits) check both folders. The
worker must be able to remove abandoned work and read the replacement
after reopening. Creating or deleting entries in the owner's settings
and moving files across that boundary in either direction must fail.
At `9c620e4bf` the combined guest passed these checks on Linux 6.18.71.
The worker also checked its private `XDG_RUNTIME_DIR`.

The [combined guest](../services/room/examples/managed/profile/first.rs)
at `23275b2f0` passed on Linux 6.18.71 in 33.852 seconds. In a Home with
settings and two other profiles, a new worker saved a file in each private
folder. On reopening, it read those edits and saw the same private machine
ID. It could neither read nor change the owner's settings or the other
app's data. The service's answers stayed unchanged during each run. The
existing profiles and both [sign-in returns](#two-verified-workers-on-one-queue)
also passed. No installed app selects this path.

## A checked XDG launch

The [broker](../services/room/src/managed/launch.rs) uses `launch_xdg` both
to reopen the new profile and to start a worker with an older profile.
Only a trusted launcher can select that entry.
For a real app it must first verify the exact package, its XDG support and
its ability to use the old session at the new paths. Nothing in the
installed session selects this entry. An app cannot request it through its
arguments, environment or picker.

Before the first process starts, a dedicated thread drops to the owner's
credentials and inspects the private directories without reading file
contents. The [file rules](../crates/protected/src/projects.rs) grant the
verified group changes only to those held profile roots and read access to
the held machine ID. The ordinary picker still excludes the rooms folder.
At launch the [child setup](../crates/launch-proof/src/launch/xdg.rs)
rechecks the identity and all five inodes. It keeps the real `HOME` and
sets the four XDG paths to the existing directories under
`~/.local/share/doma/rooms/<app>/home`.

The [launcher](../crates/launch-proof/src/launch/mounts.rs) prepares a
detached mount of the pinned machine ID. The child enters the pinned home
before it unshares its mount namespace so the working directory belongs
to the new tree. It makes the mounts private and attaches the machine ID
at the protected regular file `/etc/machine-id`. It makes that mount
read-only and forbids execution before dropping privileges. Any failure
prevents execution.

In the [guest check](../services/room/examples/managed/profile.rs), the
worker read the existing contents and saved a new file in each private
directory. It saw the private machine ID and could not open it for writing.
It could neither read nor change the owner’s separate settings or another
app’s private file. The launcher checked its own mount table and machine
ID before, during and after the run. Both stayed unchanged.

The sign-in pair also checks an older layout. Its made-up browser starts
with an existing login and an empty `.local`. It must find empty data and
state directories, save a file in each and keep the original login inode.

The test used made-up data. Restoring a real sign-in after a restart is
**untested**. Keep the room until that works and the
[checks for other writers](#one-writer-during-a-change-of-home) hold.

### An installed GTK app on a private screen

**Galculator 2.1.4 passed on Linux 6.18.71 at `f4ea1fe97`.** The
ordinary guest account and the verified launch each opened two focused
windows and restored the menu setting on the second visit. The verified
launch kept all eight permissions at **No**.

GTK 3.24.52 uses version 5 of `wl_seat`. The compositor sends it a
separate unnamed [keyboard map](PROOF_DESKTOP.md#direct-wayland) that
GTK maps for reading with `MAP_SHARED`. The [display filter](PROOF_LAUNCH.md#the-private-display)
also lets GTK and Wayland use private drawing buffers.

The [galculator guest](../services/room/examples/managed/galculator.rs)
uses the unmodified ELF from the read-only Nix store. The runner checks
the package path on the host and the launcher checks its digest in the
guest. Only this test chooses the image. Neither launch takes arguments.

First the ordinary guest account tries both visits with an empty Home,
a separate private compositor and a non-default `XDG_CONFIG_HOME`. The
test checks the focused process against its pidfd and requires that it
belongs to no managed group. Both visits must save the menu setting in
`galculator/galculator.conf` under that config folder. A failure here
stops the check before the managed profile exists.

The verified launch uses its own populated Home and display. It now
shares [admission and supervision](../services/room/src/managed/start/session.rs)
with the profile worker and the installed XDG entry. Each attempt calls
`Start` on a dedicated connection to the permission service. **Cancel**
left galculator unopened and its answers undecided. The next attempt
chose **Start** with **No** in every row. The driver removed the scripted
first-start window before reopening and checked that all eight answers
stayed the same. The combined guest also passed separately in 29.588 seconds.

Both launches use the installed system's Fontconfig settings, font cache
and Doma pointers. The managed launch uses its private XDG cache and
runtime folder for writes, including temporary files and `/dev/shm`.
It supplies no tools.

For each visit the private compositor must show a focused window whose
process matches the launcher's original pidfd and protected group. The
guest presses **Ctrl+M** to toggle the menu bar and **Ctrl+Q** to quit.
The second visit must save the opposite value in the private XDG settings.
The owner's settings, another app's data and both machine IDs must stay
unchanged.

This was a fresh offline guest with a made-up existing XDG profile.
It used no real account or installed desktop session. Keep the room
until the app's data can be migrated safely.

Follow the [single guest instructions](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest).
Set `galculator` to the installed `bin/galculator` in the Nix store.

```sh
doma_permission_guest managed "$nft" --galculator "$galculator"
```

## Open a link and come back

[The sign-in check](../services/room/src/workflow/sign_in.rs) takes a live
caller and Firefox from the launcher. It accepts one HTTPS link with a
single `redirect_uri`. An app link must have that app as its handler. A
loopback redirect must match the numeric address and port of the passed
listener. The [network broker](PROOF_NET.md) checks its kernel cookie and
owner group and limits the exception to Firefox for at most two minutes.
A failed or cancelled handoff withdraws it. The delivery function must
address only that verified browser launch. The app never gets a browser
control socket. The app and identity provider still have to validate the
sign-in request and its response.

## Two verified workers on one queue

The [combined guest](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
passed the [paired check](../services/room/examples/managed/sign_in.rs) on
Linux 6.18.71. The full `managed` guest at `e1117db94` took 25.390 seconds.
Both successive pairs used [one queue and resolver socket](PROOF_NET.md#successive-launches-on-one-queue)
in the same guest network namespace. The launcher verifies the
same fixture executable for two roles, the caller and a stand-in for
Firefox. They run as the same user in separate groups. Each has a private
channel to the launcher. Neither gets the other’s channel.

Both workers used the same pinned Wayland display at once over separate
connections. In one nonempty Home, each read its own made-up login and
wrote in its own existing XDG folders. Neither could read or change the
other login or the owner’s settings. After revocation the launcher found
both original login files unchanged in place and no copy in the shared
settings folder. The callback and the display used different descriptors.

For the caller, the [launcher](../crates/launch-proof/src/launch/callback.rs)
reserves one descriptor. After entering the group and dropping root, the
child setup listens on a kernel-chosen port at `127.0.0.1`. The program
can call `accept4` only on that descriptor. Neither program can call
`listen`. The launcher takes a duplicate from the caller’s pidfd. The
network broker checks the socket cookie and group and holds the listener
for the grant.

The permission service first refused the link. After a Yes for Firefox
the fixture returned an app link with a made-up code and state. The HTTP
request and reply crossed the packet queue on loopback. The check refused
the wrong handler, a mismatched port and a listener from another group.
The browser worker could not connect after a cancelled delivery or an
expired short network grant. During a successful handoff it could reach
neither a second port nor the same port a second time.

With the connection still open, the fixture took back network access
from the caller. In a second pair it took access from the browser.
Both times the launcher reaped both workers after the kernel killed
them and checked both groups were empty. This check used a fixture
handler list. It did not run Firefox or Claude or use a real account.

## The two Firefox returns

The [offline browser check](../services/room/src/workflow/sign_in/firefox.rs)
passed with Firefox 162.0.2. It starts headless Firefox with a fresh profile
for each return. Bubblewrap gives the test a temporary Home, a private
process list and only loopback. A local HTTPS issuer returns a made-up code
and the request's random state. The app handler must receive the full
`claude://auth` link. For the other request, Firefox must send both values
to the temporary listener. A wrong handler or port must fail the broker's
redirect check before Firefox starts.

This tests the redirect check against Doma's handler list. The disposable
profile already allows the test certificate and app handler. It skips
Firefox's prompts. The receiving app is a fixture. This run does not verify
launcher identities, packet filtering, a real account or a saved session.

On a Nix host with Bubblewrap, set `DOMA_FIREFOX` to the unwrapped Firefox
executable and `DOMA_OPENSSL` to OpenSSL 3.5, both in the Nix store. Use the
`doma_room` test executable reported by the first command as `test_program`.

```sh
tests/queue.sh cargo test -p doma-room --features workflow-proof --lib --no-run --message-format=json
tests/queue.sh "$test_program" --ignored --exact \
  workflow::sign_in::firefox::firefox_returns_to_an_app_link_and_a_temporary_listener
```

### Firefox on the managed network

At `2bcc592b5` the [separate guest check](../services/room/examples/managed/firefox.rs)
passed both the app link and loopback with Firefox 162.0.2 on Linux 6.18.71.
Each new Firefox started in its registered group with a pidfd from birth.
Both used the same disposable profile. The new caller read the marker
saved after the first return and kept its previous permission answers.
No `FILE:` request path, state or code appeared in the output.
The check uses a temporary certificate, handler settings and made-up codes.
The issuer is on the [virtual internet](../crates/room-net/tests/common/mod.rs)
inside the guest. There is no outside network adapter or owner profile.

The launcher checks the installed Firefox image against the digest supplied
by the host. It uses `clone_in` to create the child in an empty, registered
group with a socket mark and obtain its pidfd in the same call. The child
drops privileges to the separate guest user and executes the pinned image
by descriptor. The issuer omits request paths from its log. Firefox initially
knows only a landing address. The launcher checks the running executable,
both pidfds, their groups and the permission to open the link before it
puts the HTTPS redirect there. Both launches share the real kernel packet
queue with the caller.

The launcher holds the directory open and checks its identity before each
launch and after both. Both old groups must empty first. The new groups
get fresh run IDs and the same answers from the original service. Only
after the exact app link comes back does the caller save a made-up marker
in its private XDG data. The next caller must read it before the loopback
return. Both callers check the existing profile and must still be refused
the owner's settings and the other app's data.

For the app link, Firefox starts the guest handler. The launcher checks its
peer pidfd, browser group and executable before sending the exact link over
the verified caller's private channel. For loopback it refuses a substituted
port, then grants the listener duplicated from the caller's pidfd. The caller
must report the exact link or HTTP request, including the random state.

Only the fixture caller runs under the managed file and system call rules.
The browser keeps its own sandbox. Firefox under the managed file rules, a
real receiving app, a saved login and the installed desktop remain untested.
The ordinary paired launcher still requires a single owner.

With permission for this one guest, use the
[managed check](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
with `managed "$nft" --firefox "$DOMA_FIREFOX" "$DOMA_OPENSSL"`.

## Build and push

The trusted launcher holds [one build socket](../services/room/src/builds.rs)
per launch with `serve_managed`. It checks the peer pidfd and its group
before and after asking about Cargo. Doma Build uses the owner's selected
server. A denied address keeps dependency downloads off. Keep the socket
private and prevent descriptor transfer between apps. A project reaches the
app only after the [picker and kernel checks](PROOF_FILES.md). Doma Keys
remains responsible for signing and for refusing a push.

The [combined guest](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
passed this [build connection check](../services/room/examples/managed/builds.rs)
with both a fresh home and an existing XDG profile on Linux 6.18.71. The
launcher pinned one listener per launch. A dedicated thread dropped root
and served that listener outside the app's group with the launch's own
permission gate. The worker could not connect to the desktop control socket.

The first Cargo request got a refusal. After the permission service allowed
Cargo, the same worker connected again. The installed `doma-build-server
for-room` answered that the build must stay offline. While that connection
was open, the same user outside the group tried the same listener and got
a refusal. Stopping the service closed the worker's open connection.

## Build an outside edit offline

The usual managed check stops at the handshake. With `--build-env`, the
same guest also [starts a local Doma Build server](../services/room/examples/managed/cargo.rs)
as the test user. The server has its own temporary home, cache, settings
and history. It accepts only local requests. The guest has no network
adapter. The host's server selection and history stay outside the guest.

This check passed on Linux 6.18.71 in 11.147 seconds, including the Nix
development shell, startup and shutdown. The runner copied the freshly
built [Doma Cargo launcher](../services/build-server/src/bin/doma-cargo.rs)
and its SHA-256 into the guest. The trusted launcher checked the root-owned
executable against that digest before asking about **Other programs**.
With a fresh home both execution and the first build request were refused.

For the launch with an existing XDG profile, the permission service had a
Yes for Cargo before launch. The picker granted the project. An outside
writer replaced `src/main.rs` by renaming a file over it. The verified
worker started `cargo build --offline` with that project's manifest. Cargo
kept its report and cache in the app's private XDG folders. It sent two
source files through a new connection to the same listener. The installed
server and worker built the project offline in Bubblewrap. Cargo checked
the returned program against the transfer checksum. The launcher found the
unique text of the edit in the ELF file without executing it. Doma Build
recorded one successful local build for **Verified worker**. The listener
stays open until the outside report is saved. Stopping at the last reply
could interrupt the writer even after Cargo had received the program.

Only the launch with the approved Cargo executable and its private listener
got the additional file operations for the transfer. The kernel still
refused reads and changes in the other project, the owner's private file
and access to `/dev/urandom`. Report IDs now use `getrandom`. The guest did
not run Claude Desktop or open Build Monitor.

Use the [guest instructions](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
and the same permission for a single guest. Set `build_env` to the
installed `bin/doma-build-env` in the Nix store. Keep the three programs
in the same Cargo target folder.

```sh
tests/queue.sh cargo build -p doma-small-vm
tests/queue.sh cargo build -p doma-build-server --bin doma-cargo
tests/queue.sh cargo build -p doma-room --features cargo-proof --example managed
doma_permission_guest managed "$nft" --build-env "$build_env"
```

## Ask Doma Keys about one push

The [SSH agent](../services/keys/src/ssh.rs) holds the kernel's peer
pidfd and checks the sender of each message. The
[guard](../services/guard/src/bus.rs) can inspect the owner's processes
even though Doma Keys cannot. It reads the protected launch registration.
Only an explicit answer that the process is outside the managed groups
keeps the ordinary SSH rules. A missing answer, including from an older
guard, stops the connection. Update the guard first.

For a managed app the agent checks the owner, app and group, the installed
`ssh` under an installed `git push`, the receive command and the server's
SSH session binding. It offers public keys without their titles. It skips
`doma-key-look`, which would read the app's Git and SSH settings as the
unrestricted owner. Only built-in server keys give a proven name here.
The guard asks about the registered app, even after its parent has gone.
Grants for a tool or a parent cannot cover the app, so only **Once** is
available. The guard rechecks the launch after the answer. The agent
rechecks it and both programs before signing.

The private SSH test supplies the registration and the answers. A push
updated a bare repository to the expected commit. A refusal left it
unchanged. Changing the group while waiting for an answer stopped the
signature. A separate test of the guard on a private bus rejected a false
claim of group membership. These checks do not exercise a launcher grant
for the agent socket or a signed app running in a protected group.

## Push the same edit from the verified group

The [combined guest](../services/room/examples/managed/push.rs) with
`--push` passed at `520f7368b` on Linux 6.18.71 in 15.916 seconds,
including startup and shutdown. The worker
kept its original verified group, XDG profile, project selection and private
build listener. After the build, the fixture committed the outside edit in
the selected project. The worker ran the installed Git and OpenSSH.

The launcher pinned the agent with `Live::with_ssh_agent`. Doma Keys ran its
real SSH protocol and signature checks with an in-memory store and scripted
answers. The fixture looked up the peer pidfd in the protected registration
and compared the running files with the installed programs. It refused a
missing or different registration. Both SSH keys were new. The server
accepted only the generated public key and could run only `git-receive-pack`
for the disposable repository. The server's listener used loopback in a
second network namespace. The worker's packets crossed the normal network
broker inside the guest, which had no external network adapter.

Direct SSH with the same receive command got no key and raised no question.
**Once** for Git updated the remote branch to the exact commit. Its source
matched the outside edit. **No** for a different commit left the branch
unchanged. The private client key stayed in memory on the service side.
The check looked for private key material in Git's output, the questions
and the log. It also tried another Unix listener, a separate project,
the server's key file and two other devices. All were refused.

After both pushes the worker exited normally. The launcher found its
surviving child in the same protected group and held its pidfd. The child
read and changed the selected note. Opening the other project's note for
reading or writing returned a permission error. The same account opened
it both ways outside the group. The child got a cached answer for the
allowed site. A second name already in the guest's cache was refused
before the query reached the resolver.

Outside the group the same account saw a synthetic microphone on the
private PipeWire server. The child got a permission error connecting
directly and completed a registry query through the relay with no sources
visible. The [separate capture check](PROOF_DESKTOP.md#capture-in-a-verified-guest)
tests recording. Withdrawing Internet access killed the waiting child.
The other project stayed unchanged.

Only this opt-in proof with the approved installed tools, display and pinned
agent gets the extra file and process operations. Git needs private pipes,
forks, a thread for progress and the kernel's null device. The file rules
pin that device and the exact made-up account file which OpenSSH needs.
Ordinary reads and writes on sockets require the kernel socket filesystem.
The listener, descriptor transfer and network rules still apply. The test
used a verified worker and supplied the guard lookup and answers in the
fixture. Claude Desktop, the installed guard and an owner's vault remain
untested together.

Use the [same single guest](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest)
and `build_env` as above. The runner, Cargo launcher and example must share
one target folder. The host's installed system must include Git, SSH,
`sshd`, PipeWire and WirePlumber.

```sh
tests/queue.sh cargo build -p doma-small-vm -p doma-build-server --bin doma-small-vm --bin doma-cargo
tests/queue.sh cargo build -p doma-room --features push-proof --example managed
doma_permission_guest managed "$nft" --build-env "$build_env" --push
```

## Repeat the narrow checks

Use the selected Doma Build server. These checks have private fixtures.

```sh
tests/queue.sh cargo test -p doma-portal --lib -- --exact \
  service::secret::tests::a_reopened_app_gets_only_its_old_room_key \
  service::secret::tests::a_bad_caller_or_output_never_reaches_keys \
  service::secret::tests::the_launch_must_match_after_lookup_and_at_the_write \
  service::secret::tests::a_full_pipe_gets_no_key_after_the_deadline \
  service::secret::tests::cancellation_closes_the_pipe_while_keys_is_still_waiting
tests/queue.sh cargo test -p doma-portal --test service -- --exact \
  an_app_in_a_room_gets_a_key_of_its_own_and_nobody_else_gets_one
tests/queue.sh cargo test -p doma-launch-proof -p doma-room --features doma-room/managed-proof --lib -- --exact \
  launch::tests::cargo_file_calls_require_both_the_verified_tool_and_its_listener \
  launch::xdg::tests::a_different_app_directory_or_machine_id_cannot_replace_a_pin \
  workflow::profile::first::tests::a_new_profile_persists_without_copying_other_logins \
  workflow::profile::first::tests::a_verified_profile_excludes_rooms_until_the_last_holder_leaves \
  workflow::profile::first::tests::a_link_an_old_answer_or_an_incomplete_profile_blocks_creation \
  workflow::profile::legacy::only_a_verified_reopen_completes_the_ordinary_room \
  workflow::profile::legacy::a_conflict_or_incomplete_room_stays_untouched \
  managed::launch::tests::an_existing_profile_keeps_its_room
tests/queue.sh cargo test -p doma-room --features cargo-proof --example managed -- --exact \
  cargo::the_build_listener_stays_until_the_final_report_is_saved
tests/queue.sh cargo test -p doma-protected -p doma-launch-proof --features doma-launch-proof/push-proof --lib -- --exact \
  projects::tests::only_the_pinned_sink_and_sockfs_streams_get_ordinary_io \
  projects::tests::the_ssh_agent_and_build_listener_are_independent \
  launch::tests::git_needs_the_agent_and_display_and_cannot_open_another_channel
tests/queue.sh cargo test -p doma-room-files --lib -- --exact \
  calls::tests::a_no_stops_even_an_open_listing \
  calls::tests::only_the_chosen_project_sees_an_external_save
tests/queue.sh cargo test -p doma-room -p doma-room-net --features doma-room/workflow-proof \
  --lib --test builds --test outside -- --exact \
  workflow::profile::tests::sign_in_stays_private_and_conflicts_keep_the_room \
  workflow::profile::tests::all_four_roots_stay_pinned_and_every_nested_entry_is_checked \
  workflow::sign_in::tests::sign_in_returns_only_to_the_registered_app_or_its_exact_listener \
  sign_in_opens_only_the_web_link_and_the_return_to_the_app \
  shared::tests::callback_requires_the_exact_listener_and_expires \
  shared::tests::cancelled_sign_in_closes_only_its_own_callback \
  shared::tests::cache_and_names_belong_to_the_group \
  knowing_the_build_socket_is_no_proof_of_the_callers_group \
  only_an_app_that_may_start_cargo_builds \
  builds::tests::only_an_app_that_may_go_everywhere_has_something_downloaded
tests/queue.sh cargo test -p doma-guard-service --test service -- --exact \
  a_key_question_cannot_name_a_launch_for_an_unmanaged_process \
  a_key_is_asked_about_over_the_bus
tests/queue.sh cargo test -p doma-keys --lib -- --exact \
  rights::tests::a_managed_push_cannot_use_the_terminal_or_a_tools_permission
tests/queue.sh cargo test -p doma-keys-service --test ssh -- --exact \
  a_managed_push_needs_its_own_yes_and_never_gets_the_private_key \
  no_signature_if_the_launch_changes_while_keys_asks \
  an_older_guard_cannot_assert_that_an_ssh_client_is_outside \
  an_agent_that_pushes_is_one_question_with_everything_in_it \
  a_no_ends_the_push_and_says_which_key_it_was
```

The file tests exercise the FUSE handlers without a mount. The link test
uses a stand-in for each app. The SSH tests use real Git, SSH, a loopback
repository and Doma's agent with a disposable key. The build broker test
checks the handoff. To exercise Cargo itself, use the single ignored test
`an_app_builds_in_its_room_with_the_local_build_server` in
[room.rs](../services/build-server/tests/room.rs). It needs Bubblewrap, the
built worker and a toolchain. If the server cannot nest Bubblewrap, request
the test program [with --no-run](TESTING.md#remote-rust-builds). Bind the
returned target directory at `/target` in the isolated test root so that
both compiled-in program paths resolve. Success requires the expected
program output, a local binary and one successful build report.

## What still has to work together

Use an isolated session with disposable accounts, separate profiles and a
private Git server. Exercise both returns from an actual Firefox sign-in.
Try the other app's port, a second port and an expired callback. None may
connect. Restart Claude Desktop and check the existing sign-in. Have
another editor replace a file in the chosen project. Build the new contents
through Cargo, verify the app and server in Build Monitor and check the
pushed commit in the private repository. Verify that no private SSH key
reaches Claude or a child. Reject another push and check the remote ref is
unchanged. From a surviving child, try another project, a denied domain
with cached DNS and the microphone. All three must still be refused.
A skipped check or a stand-in cannot establish this result.
