#!/usr/bin/env bash
# side-by-side.sh MOST NAME... -- COMMAND...: runs the command once for each name, never more than MOST at once. `{}` in it stands for the
# name. The next one starts as soon as one of them ends.
#
# All of them run, also after one has failed. What each says goes into a file of its own, and only that of a failed one is shown. The names of
# the failed ones go into the file DOMA_FAILED, and the last status says whether there are any. Whoever ends this ends the commands, too.
#
# `nix run .#check-release` runs the VM tests with it.
set -euo pipefail
most=$1
shift
names=()
while [ "$1" != -- ]; do
  names+=("$1")
  shift
done
shift

logs=$(mktemp -d)
# By the number of its process: the name, and the second in which it began.
declare -A running=() began=()
ends() {
  if [ ${#running[@]} -gt 0 ]; then
    # The program that Ctrl+C ends is this one. Commands in the background don't hear it.
    kill "${!running[@]}" 2>/dev/null || true
    wait
  fi
  rm -r "$logs"
}
trap ends EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

next=0
failed=0
while [ "$next" -lt ${#names[@]} ] || [ ${#running[@]} -gt 0 ]; do
  while [ "$next" -lt ${#names[@]} ] && [ ${#running[@]} -lt "$most" ]; do
    name=${names[next]}
    next=$((next + 1))
    echo "== $name begins, $next of ${#names[@]}"
    "${@//'{}'/$name}" > "$logs/$name" 2>&1 < /dev/null &
    running[$!]=$name
    began[$!]=$SECONDS
  done
  status=0
  wait -n -p ended "${!running[@]}" || status=$?
  name=${running[$ended]}
  took=$((SECONDS - began[$ended]))
  unset "running[$ended]"
  if [ "$status" = 0 ]; then
    echo "== $name passed after $took seconds"
  else
    failed=1
    echo "== $name failed after $took seconds. This is what it said:"
    cat "$logs/$name"
    echo "== End of $name"
    [ -z "${DOMA_FAILED-}" ] || echo "$name" >> "$DOMA_FAILED"
  fi
done
exit "$failed"
