# Real files before replacing rooms

The second [permissions check](PERMISSIONS_WITHOUT_ROOMS.md) is **pending**. The
`projects` feature of `doma-protected` is off by default. It installs nothing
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
- This is an experiment with ordinary files. The broker still needs integration
  with the installed launch and picker services, a strategy for recovering
  pinned state after a crash, and rules for the app's executable, libraries
  and IPC. It cannot replace an app's private view of a folder.

## Running the check

The named checks in `crates/protected/src/projects/tests.rs` execute the
generated instructions on made-up objects and check picker and timeout rules.
They cannot establish kernel acceptance, hook order or listener failure.

Build the isolated check with
`tests/queue.sh cargo build -p doma-protected --features projects --example project_files`.
Only in an explicitly authorised disposable Doma test machine, run
`project_files` as root with the test harness's `DOMA_TEST_VM`, a writable cgroup
v2 hierarchy, bpffs on `/sys/fs/bpf`, kernel BTF, BPF LSM and fanotify permission
events. No desktop or owner's files are needed. It creates its own cgroup and
test home. A child loses privileges, edits and atomically saves a project,
tries forbidden operations, opens an unexpected file once, then tries a denial,
a timeout and a listener that closes with an open pending. Any missing facility,
timeout, unexpected success or wrong final contents fails the check.
