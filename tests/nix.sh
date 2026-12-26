#!/usr/bin/env bash
# Nix for a computer that doesn't have it: the same commands, in a container that podman runs without root.
#
#   tests/nix.sh build .#checks.x86_64-linux.settings
#   tests/nix.sh run .#check
#
# If nix is installed, this is just nix. All agents share one container, `doma-nix`, and what it has built stays in the
# volume of the same name. The volume grows to hundreds of gigabytes. This removes both:
#
#   podman rm --force doma-nix && podman volume rm doma-nix
#
# Nothing here opens a window, so `nix run .#vm` needs a real Nix. DOMA_NIX_NAME picks another container and volume.
set -euo pipefail
[ $# -gt 0 ] || { sed -n '2,12s/^# \{0,1\}//p' "$0" >&2; exit 2; }
command -v nix > /dev/null && exec nix "$@"
command -v podman > /dev/null || { echo "nix: neither Nix nor podman is installed" >&2; exit 1; }

name=${DOMA_NIX_NAME:-doma-nix}
image=docker.io/nixos/nix:2.36.1
repository=$(git rev-parse --show-toplevel)
history=$(realpath "$(git rev-parse --git-common-dir)")

# Most of the processors, because whatever else wants one goes first (cpu-shares: a tenth of the usual weight). The memory is
# what tests/queue.sh leaves of 90%. A VM test needs about 8 GB together with its build.
processors=$(getconf _NPROCESSORS_ONLN)
gigabytes=$(awk '/^MemTotal/ { print int($2 / 1000000) }' /proc/meminfo)
memory=$((gigabytes * 4 / 10)); [ "$memory" -ge 8 ] || memory=8
[ "$memory" -le $((gigabytes * 6 / 10)) ] || memory=$((gigabytes * 6 / 10))
cores=$((processors * 85 / 100)); [ "$cores" -ge 1 ] || cores=1
# Each of Doma's programs is a build of its own. Most of one runs on a single processor, and it takes up to 3 GB.
jobs=$((memory / 5)); [ "$jobs" -le "$cores" ] || jobs=$cores

options=(
  --memory="${memory}g" --pids-limit=3000 --cpus="$cores" --cpu-shares=100
  # What Nix's own sandbox and the VMs need.
  --cap-add=SYS_ADMIN,MKNOD,DAC_READ_SEARCH --security-opt=label=disable --security-opt=unmask=ALL
  --volume "$name:/nix" --volume "$repository:$repository:ro"
  --env XDG_CACHE_HOME=/nix/.cache
)
# The Git folder of a worktree is somewhere else.
[[ $history/ = "$repository"/* ]] || options+=(--volume "$history:$history:ro")
[ -e /dev/kvm ] && options+=(--device /dev/kvm)
# podman passes a proxy on, but on this computer's own address the container would look for it inside itself.
proxy=${HTTPS_PROXY:-${https_proxy:-}}
[[ $proxy =~ ^[a-z]+://([^@/]*@)?(127\.0\.0\.1|localhost):([0-9]+) ]] && options+=(--network="pasta:-T,${BASH_REMATCH[3]}")
settings="experimental-features = nix-command flakes
build-users-group = nixbld
sandbox = true
sandbox-fallback = false
max-jobs = $jobs
cores = $cores
keep-outputs = true"
made=$(printf '%s\n' "$image" "$settings" "${options[@]}" | sha256sum | cut -c1-16)

lock=${XDG_RUNTIME_DIR:-/tmp}/$name.lock
exec 9>> "$lock"
ready() { [ "$(podman container inspect "$name" --format '{{.State.Running}} {{.Config.Labels.made}}' 2> /dev/null)" = "true $made" ]; }
flock --shared 9
while ! ready; do
  # Another folder, proxy or version of this script needs another container. Whoever still builds in the old one finishes.
  flock --unlock 9
  flock --exclusive --nonblock 9 || { echo "nix: waiting for builds in another folder" >&2; flock --exclusive 9; }
  if ! ready; then
    podman rm --force --ignore "$name" > /dev/null
    podman run --detach --name "$name" --label made="$made" "${options[@]}" --env NIX_CONFIG="$settings" "$image" \
      nix daemon > /dev/null 9>&-
  fi
  flock --unlock 9
  flock --shared 9
done

# A link to the result would lead nowhere outside of the container, and the source is read-only in there.
if [ "$1" = build ]; then shift; set -- build --no-link --print-out-paths "$@"; fi
terminal=(--interactive); [ -t 0 ] && [ -t 1 ] && terminal+=(--tty)
# Only here and not for the whole container: a daemon that finds this variable calls itself without end.
exec podman exec "${terminal[@]}" --env NIX_REMOTE=daemon --workdir "$PWD" "$name" nix "$@"
