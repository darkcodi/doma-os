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
- This is an experiment with ordinary files. The broker still needs integration
  with the installed launch and picker services, a strategy for recovering
  pinned state after a crash, and rules for the app's executable, libraries
  and IPC. It cannot replace an app's private view of a folder.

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
uses the permission service for the project selection.

## Running the check

The named checks in `crates/protected/src/projects/tests.rs` execute the
generated instructions on made-up objects and check picker and timeout rules.
They cannot establish kernel acceptance, hook order or listener failure.

With permission, run [the files guest](PERMISSIONS_WITHOUT_ROOMS.md#running-one-check-in-a-guest).
Its harness sets `DOMA_TEST_VM` inside the machine and mounts cgroup v2 and
bpffs. The kernel needs BTF, BPF LSM and fanotify permission events. The test
creates its own group and home there. A missing facility fails the check.
