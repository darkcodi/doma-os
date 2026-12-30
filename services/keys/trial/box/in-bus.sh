#!/usr/bin/env bash
# in-bus.sh LOGNAME [KEYRING-PASSWORD|-] -- COMMAND: runs COMMAND in a closed box: no network, an own home, an own bus with oo7,
# and writes the calls to org.freedesktop.secrets to apps/LOGNAME.calls
here=$(dirname "$(realpath "$0")")
name=$1; shift; [ "$1" = -- ] && shift
mkdir -p "$here/apps/home-$name"
exec bwrap --unshare-net --unshare-pid --die-with-parent --ro-bind /nix /nix --ro-bind /etc /etc --ro-bind /run/current-system /run/current-system \
  --ro-bind /bin /bin --ro-bind /usr /usr \
  --ro-bind /sys /sys --proc /proc --dev /dev --tmpfs /tmp --tmpfs /run/user/1000 --chmod 700 /run/user/1000 --bind "$here/apps/home-$name" /home/amber --bind "$here/apps" /out --ro-bind "$here" /try \
  --clearenv --setenv HOME /home/amber --setenv PATH /run/current-system/sw/bin --setenv XDG_RUNTIME_DIR /run/user/1000 --setenv LANG C.UTF-8 \
  --setenv XDG_CURRENT_DESKTOP "${DESK:-Doma}" --setenv NAME "$name" --setenv SERVER "${SERVER:-oo7}" --chdir /home/amber \
  bash /try/inside.sh "$@"
