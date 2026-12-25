#!/usr/bin/env bash
# Does what is committed compile, without anything that only lies in this folder? Needed when several agents work in one
# folder, because a commit can miss a file that is there for everybody who looks.
#
#   tests/head.sh                 the last commit
#   tests/head.sh 1a2b3c4         another one
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
commit=$(git rev-parse --short "${1:-HEAD}^{commit}")
# Cargo builds this copy in a folder of its own, so it isn't in anybody's way. The next time, only changes are compiled.
mkdir -p "${CARGO_TARGET_DIR:-target}/head/source"
copy=$(cd "${CARGO_TARGET_DIR:-target}/head" && pwd)
exec 9> "$copy/lock"
flock 9
# With a list of files of its own, Git replaces only those that are different, and leaves the real one alone. It goes into
# the copy to do that, and wouldn't find a repository that is named from here.
GIT_INDEX_FILE=$copy/index git --git-dir="$(git rev-parse --absolute-git-dir)" --work-tree="$copy/source" \
  read-tree --reset -u "$commit"

queue=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/queue.sh
cd "$copy/source"
if CARGO_TARGET_DIR=$copy/target "$queue" cargo check --workspace --all-targets --keep-going --locked --message-format short \
  > "$copy/log" 2>&1 9>&-; then
  echo "$commit compiles"
else
  echo "$commit does NOT compile. All of it is in $copy/log"
  grep -E '(^|: )error' "$copy/log" | head -40
  exit 1
fi
