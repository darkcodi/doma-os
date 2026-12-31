#!/usr/bin/env bash
# try.sh BOX NAME WHAT: runs one of the trials in here with real apps, in a closed box without a network, with a home folder and a message bus of
# its own. The Secret Service is the example `apps` of this crate, which answers each question as ANSWER says (`no,once`).
#
#   mkdir BOX; ln -s STORE BOX/chromium; cp target/debug/examples/apps BOX/
#   ANSWER=no services/keys/trial/box/try.sh BOX first chromium.sh one long
#
# BOX has links to packages from nixpkgs: chromium, signal-desktop, vscodium, libsecret, gh, dbus, xvfb, xdg-desktop-portal. What the service says
# is in BOX/NAME.keys, the calls in BOX/NAME.calls, and the home folder stays in BOX/home-NAME for the next time.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
box=$(realpath "$1")
name=$2
shift 2
mkdir -p "$box/home-$name"
bind=()
for place in /nix /etc /bin /usr /sys /run/current-system; do bind+=(--ro-bind "$place" "$place"); done
keep=()
# See `examples/apps.rs` for these.
for one in ANSWER FROM SEED CLOSED OLD; do if [ -n "${!one:-}" ]; then keep+=(--setenv "$one" "${!one}"); fi; done
exec bwrap --unshare-net --unshare-pid --die-with-parent "${bind[@]}" --proc /proc --dev /dev --tmpfs /tmp \
  --tmpfs /run/user/1000 --chmod 700 /run/user/1000 --bind "$box/home-$name" /home/amber --bind "$box" /box --ro-bind "$here" /try \
  --clearenv "${keep[@]}" --setenv HOME /home/amber --setenv PATH /run/current-system/sw/bin --setenv XDG_RUNTIME_DIR /run/user/1000 \
  --setenv XDG_CURRENT_DESKTOP Doma --setenv LANG C.UTF-8 --setenv NAME "$name" --setenv DISPLAY :7 --chdir /home/amber \
  bash /try/inside.sh "$@"
