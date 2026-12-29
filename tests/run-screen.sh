#!/usr/bin/env bash
# Starts a complete Doma session without a monitor: tests/run-screen.sh [OPTION…] STAGE [-- COMMAND…]
#
#   STAGE            a build, as tests/stage.sh makes it
#   COMMAND          runs in the session, and the session ends with it. Without one, it runs until Ctrl+C, SIGTERM, or
#                    until the session ends by itself
#   --fixture NAME   what is in the home folder: one of tests/fixtures. temporary-home, unless named
#   --display SIZE   such as 1440x900 or 2560x1440@60*1.5. Can be repeated. The fixture's, unless named
#   --network        lets programs in there reach the network
#   --keep           leaves the folder of the session where it is, for a look at its log and files
#
# Without a COMMAND, it prints one line of JSON as soon as the session is there: its sockets, bus, home folder and log. Any
# program can use those from outside. A COMMAND finds them in its environment: WAYLAND_DISPLAY, DBUS_SESSION_BUS_ADDRESS,
# DOMA_SCREEN_SOCKET, and the programs of STAGE in PATH.
#
# The session has a home folder, a message bus and sockets of its own, all in one temporary folder. With bubblewrap it sees
# nothing of yours, can write nowhere else, and ends completely with this script. Ends with the code of COMMAND, or with 1
# if the session doesn't start.
set -euo pipefail

usage() { sed -n '2,/^set /{/^#/s/^# \{0,1\}//p}' "$0" >&2; exit 2; }
fail() { echo "$*" >&2; exit 1; }

# --- Inside -------------------------------------------------------------------------------------------------------------

# The second half of this script, in a process of its own: the first one of the sandbox, if there is one. When it ends, the
# kernel ends everything else in there.
inside() { # folder, stage, displays as arguments of the session manager, --, command
  local folder=$1 stage=$2 manager= line='' ready='' code=0
  shift 2
  local displays=()
  while [ "$1" != -- ]; do displays+=("$1"); shift; done
  shift

  stop() {
    trap '' TERM HUP
    [ -z "${running:-}" ] || kill -TERM "$running" 2>/dev/null || true
    if [ -n "$manager" ] && kill -TERM "$manager" 2>/dev/null; then
      # It gives its parts 10 seconds to save.
      read -r -t 20 line <&8 || kill -KILL "$manager" 2>/dev/null || true
    fi
    exit "$1"
  }
  trap 'stop 143' TERM HUP

  # First its number, then its ready line, and after its end how it ended. So whoever reads never has to look twice.
  exec 8< <(
    trap - TERM HUP
    bash -c 'echo $$; exec "$@" 3>&1 >>"$0" 2>&1' "$folder/log" \
      "$stage/bin/doma-session-manager" --virtual "$folder" --build "$stage" --ready-fd 3 "${displays[@]}" || code=$?
    echo "ended with $code"
  )
  read -r manager <&8
  read -r -t 60 ready <&8 || ready="didn't start within a minute"
  if [[ $ready != \{* ]]; then
    echo "The session $ready. The end of its log:" >&2
    tail -n 40 "$folder/log" >&2
    [[ $ready != ended* ]] || manager=
    stop 1
  fi

  if [ $# -eq 0 ]; then
    jq -c --arg folder "$folder" \
      '. + {home: ($folder + "/home"), runtime: ($folder + "/run"), log: ($folder + "/log")}' <<<"$ready"
    read -r line <&8 || true
    manager=
    echo "The session $line." >&2
    [ "$line" = "ended with 0" ] || code=1
    stop "$code"
  fi

  export XDG_RUNTIME_DIR=$folder/run WAYLAND_DISPLAY=wayland-doma-0 XDG_CURRENT_DESKTOP=Doma XDG_SESSION_TYPE=wayland
  DBUS_SESSION_BUS_ADDRESS=$(jq -r .bus <<<"$ready")
  DOMA_SCREEN_SOCKET=$(jq -r .screen <<<"$ready")
  export DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS=$DBUS_SESSION_BUS_ADDRESS DOMA_SCREEN_SOCKET
  export PATH=$stage/bin:$PATH
  # Beside this script, so that a signal reaches the script at once.
  "$@" <&0 8<&- &
  running=$!
  wait "$running" || code=$?
  running=
  stop "$code"
}

if [ "${1:-}" = --inside ]; then
  shift
  inside "$@"
fi

# --- What is wanted -----------------------------------------------------------------------------------------------------

repository=$(cd "$(dirname "$0")/.." && pwd)
fixture=temporary-home displays=() network= keep= stage=
while [ $# -gt 0 ]; do
  case $1 in
    --fixture) fixture=${2:-}; shift 2 || usage ;;
    --display) displays+=("${2:-}"); shift 2 || usage ;;
    --network) network=yes; shift ;;
    --keep) keep=yes; shift ;;
    --) shift; break ;;
    -*) usage ;;
    *) [ -z "$stage" ] || usage; stage=$1; shift ;;
  esac
done
[ -n "$stage" ] || usage
command -v jq >/dev/null || fail "tests/run-screen.sh needs jq."
for program in doma-session-manager doma-fake; do
  [ -x "$stage/bin/$program" ] || fail "$stage has no $program. Make it with tests/stage.sh."
done
stage=$(realpath "$stage")
[ -f "$repository/tests/fixtures/$fixture/fixture.toml" ] ||
  fail "There is no fixture $fixture. These are there: $(cd "$repository/tests/fixtures" && echo *)"

# --- A folder for it ----------------------------------------------------------------------------------------------------

# A socket's path can have 107 characters, and the longest name below this folder is /run/doma/wayland-direct.
base=$(realpath "${TMPDIR:-/tmp}")
[ ${#base} -le 64 ] || base=/tmp
folder=$(mktemp -d "$base/doma-screen.XXXXXX")
name=${folder##*/}
child=
finish() {
  local code=$?
  trap '' TERM INT HUP
  # Without a sandbox, a program can outlive its parent. Its home folder tells whose it is.
  local left
  left=$(grep -lzxs "HOME=$folder/home" /proc/[0-9]*/environ | cut -d / -f 3) || true
  [ -z "$left" ] || kill -KILL $left 2>/dev/null || true
  if [ -n "$keep" ]; then
    echo "Its files are in $folder" >&2
  else
    # Frozen snapshots can't be written to, and so not removed.
    chmod -R u+rwX "$folder" 2>/dev/null || true
    rm -rf "$folder"
  fi
  exit "$code"
}
trap finish EXIT

export LC_ALL=C.UTF-8
clean=(env -i "PATH=$stage/bin:/run/current-system/sw/bin:/usr/bin:/bin" "USER=${USER:-doma}" "LOGNAME=${USER:-doma}"
  "HOME=$folder/home" "TMPDIR=$folder/tmp" "DOMA_SCREEN=$name" "DOMA_PERSISTENT=$folder/persistent"
  "DOMA_STORE=$folder/store" "DOMA_APPS=$folder/apps"
  "DOMA_STATE=$folder/home/.local/state/doma" "DOMA_PROFILE=$folder/home/.config/doma"
  "DOMA_PICTURES=$folder/captures" "DOMA_LOGS=$folder/logs")
# Under Nix, programs aren't in /usr/bin.
[ -x /usr/bin/bash ] || clean+=("PATH=$stage/bin:$PATH")
for variable in TERM DOMA_LOG RUST_BACKTRACE LD_LIBRARY_PATH; do
  [ -z "${!variable:-}" ] || clean+=("$variable=${!variable}")
done
mkdir "$folder/persistent" "$folder/tmp" "$folder/captures" "$folder/logs"
prepared=$("${clean[@]}" "$stage/bin/doma-fake" home "$repository/tests/fixtures/$fixture")
while IFS= read -r variable; do clean+=("$variable"); done \
  < <(jq -r '.environment | to_entries[] | "\(.key)=\(.value)"' <<<"$prepared")
[ ${#displays[@]} -gt 0 ] || displays=("$(jq -r .display <<<"$prepared")")

# --- The sandbox --------------------------------------------------------------------------------------------------------

sandbox=()
if command -v bwrap >/dev/null && bwrap --unshare-all --ro-bind / / --proc /proc --dev /dev true 2>/dev/null; then
  sandbox=(bwrap --unshare-all --as-pid-1 --die-with-parent --info-fd 7
    --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run/user)
  # Where your own files are. What a session needs from there comes back below, to read only.
  [ ! -d "${HOME:-/}" ] || [ "${HOME:-/}" = / ] || sandbox+=(--tmpfs "$HOME")
  # Which apps you have. A menu would show others on each computer.
  for apps in /usr/share/applications /usr/local/share/applications; do
    [ ! -d "$apps" ] || sandbox+=(--tmpfs "$apps")
  done
  sandbox+=(--ro-bind "$repository" "$repository" --ro-bind "$stage" "$stage" --bind "$folder" "$folder")
  # An app in a room has a network and a home folder of its own, which take these.
  sandbox+=(--dev-bind-try /dev/net/tun /dev/net/tun --dev-bind-try /dev/fuse /dev/fuse)
  [ -z "$network" ] || sandbox+=(--share-net)
  sandbox+=(--chdir "$folder/home")
else
  echo "Without bubblewrap, the programs of this session can reach your files." >&2
fi

arguments=()
for display in "${displays[@]}"; do arguments+=(--display "$display"); done
"${sandbox[@]}" "${clean[@]}" bash "$repository/tests/run-screen.sh" --inside "$folder" "$stage" "${arguments[@]}" -- "$@" \
  <&0 7>"$folder/info" &
child=$!

# Whoever stops this script stops the one inside. It only hears SIGTERM: a shell ignores Ctrl+C in what it runs beside itself.
stopped=
pass_on() {
  local first=$child
  stopped=$1
  [ ${#sandbox[@]} -eq 0 ] || first=$(jq -r '."child-pid"' "$folder/info" 2>/dev/null) || first=$child
  kill -TERM "${first:-$child}" 2>/dev/null || true
}
trap 'pass_on 143' TERM HUP
trap 'pass_on 130' INT
code=0
while true; do
  wait "$child" && code=0 || code=$?
  # A signal ends `wait` as well.
  kill -0 "$child" 2>/dev/null || break
done
[ -z "$stopped" ] || code=$stopped
exit "$code"
