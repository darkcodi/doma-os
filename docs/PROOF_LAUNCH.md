# A verified program in the combined check

The [combined check](PERMISSIONS_WITHOUT_ROOMS.md#check-one-launch-from-start-to-revocation)
passed in a disposable guest on Linux 6.18.71. It uses the real permission
service on a private bus, a fresh home and a private network. No installed
session starts this launcher.

## What the launcher trusts

The trusted side supplies the app ID, an installed ELF file and its expected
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
in the generated kernel instructions and refusal of existing profiles.

## What remains

This launch requires a fresh disposable home with no hidden entries.
An existing private home, sign-in or empty-folder view still needs its
room. The fixture supplies a fixed list of tools before launch. It does
not handle a new tool discovered later, a full desktop, a browser login
or a real build and push. The [workflow checks](PROOF_WORKFLOWS.md)
and [desktop checks](PROOF_DESKTOP.md) still apply.
