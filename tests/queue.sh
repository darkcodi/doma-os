#!/usr/bin/env bash
# Runs a heavy command when it is its turn, so that several agents can build on one computer that its owner still uses.
#
#   tests/queue.sh cargo test -p doma-explorer
#   tests/queue.sh tests/stage.sh target /tmp/doma-build
#
# All agents and all clones on a computer share one line. Whoever comes first goes first, and the command's result is passed
# on. Only for commands that end by themselves: one place is taken until then.
#
#   DOMA_QUEUE_PLACES   how many commands run at once. Without it: one for each 10 GB of memory and 2 processors
#   DOMA_QUEUE_DIR      where the line is, for a line of its own
set -u
[ $# -gt 0 ] || { sed -n '2,12s/^# \{0,1\}//p' "$0" >&2; exit 2; }
# Remote Rust jobs are admitted by the other computer. Leave this computer's
# queue, processor count and test thread count for things that actually run here.
# Ask the installed launcher, so aliases and options mean the same in both places.
remote_cargo() {
  if command -v doma-build-server >/dev/null; then
    doma-build-server active "$@" && return 0
    [ "$?" = 1 ] || exit 101
    return 1
  fi
  [ "${DOMA_BUILD_REMOTE:-}" = 1 ]
}
if [ "${DOMA_BUILD_LOCAL:-}" != 1 ]; then
  case $1 in
    cargo|doma-cargo|cargo-nextest)
      if [ -n "${DOMA_BUILD_CHANNEL:-}" ]; then
        exec cargo "${@:2}"
      elif remote_cargo -- "${@:2}"; then
        command -v doma-cargo >/dev/null || { echo "Remote builds need doma-cargo." >&2; exit 101; }
        DOMA_BUILD_REMOTE=1 exec doma-cargo "${@:2}"
      fi
      ;;
    *stage.sh)
      if [[ "$1" -ef "$(dirname "$0")/stage.sh" ]] && {
        [ -n "${DOMA_BUILD_CHANNEL:-}" ] || remote_cargo
      }; then
        DOMA_BUILD_REMOTE=1 exec "$@"
      fi
      ;;
  esac
fi
# Something that already has a place doesn't wait for another one.
[ -n "${DOMA_QUEUE_PLACE:-}" ] && exec "$@"

processors=$(getconf _NPROCESSORS_ONLN)
gigabytes=$(awk '/^MemTotal/ { print int($2 / 1000000) }' /proc/meminfo)
places=${DOMA_QUEUE_PLACES:-$((gigabytes / 10 < processors / 2 ? gigabytes / 10 : processors / 2))}
[ "$places" -ge 1 ] || places=1
# All places together use at most nine tenths of the processors.
jobs=$((processors * 9 / 10 / places)); [ "$jobs" -ge 1 ] || jobs=1
export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-$jobs} RUST_TEST_THREADS=${RUST_TEST_THREADS:-$((jobs * 2))}

folder=/run/user/$UID; [ -w "$folder" ] || folder=/tmp/$UID
folder=${DOMA_QUEUE_DIR:-$folder/doma-queue}
mkdir -p -m 700 "$folder/line" || exit 1

# The owner's programs go first, and if memory runs out, the kernel ends a build and not the browser.
gently=()
command -v nice > /dev/null && gently+=(nice -n 15)
command -v ionice > /dev/null && gently+=(ionice -c 3)
command -v choom > /dev/null && gently+=(choom -n 700 --)
# A limit that holds for all places together, whatever a command starts. Where systemd doesn't run, the places have to do.
if [ -z "${DOMA_QUEUE_DIR:-}" ] && systemctl --user set-property --runtime doma-builds.slice \
  MemoryMax=50% MemorySwapMax=5% CPUQuota=$((processors * 90))% TasksMax=6000 2> /dev/null; then
  # Newer ones would replace `${name}` in the words of the command.
  as_it_is=(); [[ $(systemd-run --help) = *--expand-environment* ]] && as_it_is=(--expand-environment=no)
  gently=(systemd-run --user --scope --quiet --collect "${as_it_is[@]}" --slice=doma-builds.slice -- "${gently[@]}")
fi

ticket=$folder/line/$(date +%s%N)-$$
: > "$ticket"
trap 'rm -f "$ticket"' EXIT
trap 'exit 143' TERM HUP
trap 'exit 130' INT

# The oldest ticket of somebody who is still there.
first() {
  local one
  for one in "$folder"/line/*; do
    [ -d "/proc/${one##*-}" ] && { echo "$one"; return; }
    rm -f "$one"
  done
}

said=
while :; do
  if [ "$(first)" = "$ticket" ]; then
    for ((place = 1; place <= places; place++)); do
      exec 8> "$folder/$place"
      if flock -n 8; then
        rm -f "$ticket"
        export DOMA_QUEUE_PLACE=$place
        # This shell holds the place. The command doesn't get the open file, or a program that a test forgot to end would
        # hold it forever.
        "${gently[@]}" "$@" 8>&- <&0 &
        child=$!
        # A command in the background of a script doesn't get Ctrl+C.
        trap 'kill -TERM $child 2> /dev/null' TERM HUP INT
        wait $child; result=$?
        while kill -0 $child 2> /dev/null; do wait $child; result=$?; done
        exit $result
      fi
      exec 8>&-
    done
  fi
  [ -n "$said" ] || { echo "queue: in line, $(($(find "$folder/line" -type f | wc -l) - 1)) before this one, $places at once" >&2; said=1; }
  sleep 1
done
