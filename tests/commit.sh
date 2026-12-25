#!/usr/bin/env bash
# Commits exactly these files, whatever other agents have changed or staged in the same folder. One commit at a time.
#
#   tests/commit.sh -m "Refuse import cycles" crates/profile/src/load.rs crates/profile/tests/rules.rs
#
# More -m add paragraphs, as with git commit. A file is committed whole: if somebody else has changed it too, their lines go
# along, so look at `git diff FILE` first.
set -euo pipefail
messages=()
while [ "${1:-}" = -m ]; do messages+=(-m "${2:?a message belongs after -m}"); shift 2; done
if [ ${#messages[@]} -eq 0 ] || [ $# -eq 0 ]; then sed -n '2,7s/^# \{0,1\}//p' "$0" >&2; exit 2; fi

exec 9> "$(git rev-parse --git-common-dir)/doma-commit.lock"
flock -w 120 9 || { echo "commit: somebody else has been committing for two minutes" >&2; exit 1; }
git add --all -- "$@"
if git diff --cached --quiet -- "$@"; then echo "commit: nothing has changed in $*" >&2; exit 0; fi
git commit --quiet --only "${messages[@]}" -- "$@"
git log -1 --format='%h %s'
