#!/usr/bin/env bash
# Runs the trial with Firefox in a real room of Doma: room.sh TARGET STAGE [APP] [OUT]
#
#   TARGET   where cargo compiled, after `cargo build -p doma-keys-firefox --bins --examples`
#   STAGE    a build of Doma, as tests/stage.sh makes it
#   OUT      a folder for pictures and the log
#   APP      firefox, unless named. For any other app, it checks that there is no way to the keys
#
# It takes the Developer Edition from nixpkgs, because the normal Firefox only takes an add-on that Mozilla has signed.
set -euo pipefail

if [ "${1:-}" = --inside ]; then
  files=$2 app=$3 trial=$(realpath "$2/trial") messenger=$(realpath "$2/messenger")
  own=$HOME/.local/share/doma/rooms/$app/home
  mkdir -p "$HOME/out" "$own/.mozilla/native-messaging-hosts" "$own/.config/trial" "$HOME/.local/state/doma/permissions"
  # The room gets the folder, so it has to be there first, as root makes it on a real computer.
  mkdir -p "$XDG_RUNTIME_DIR/doma-keys/firefox"
  ln -s /etc/firefox/doma/keys.json "$own/.mozilla/native-messaging-hosts/os.doma.keys.json"
  echo '{"app":"'"$app"'","name":"Firefox","icon":"firefox","source":"nixpkgs","decided":true,"levels":{"internet":"yes","folders":"yes","programs":"yes"}}' \
    >"$HOME/.local/state/doma/permissions/$app.json"
  # Doma opens the files of Firefox only for the real one, and `trial.nix` makes this one here. So that is off, as somebody can do it in
  # Control Panel. This is the bus of the virtual screen.
  busctl --address="$DBUS_SYSTEM_BUS_ADDRESS" call os.doma.Guard /os/doma/Guard os.doma.GuardFiles1 Change s '{"step":"open","thing":"firefox"}'
  cd "$HOME"
  bwrap --dev-bind / / --tmpfs /etc/firefox --ro-bind "$files/etc" /etc/firefox \
    doma-room run --app "$app" --name Firefox --icon firefox --package "$trial" -- "$trial/bin/trial" &
  code=0
  [ "$app" = firefox ] || export OTHER=1
  MESSENGER=$messenger/bin/doma-keys-firefox timeout 1200 "$trial/bin/try" check "$own/.config/trial/control" "$HOME/out" || code=$?
  [ "$code" = 0 ] || cat "$own/.config/trial/log" || true
  cp "$own/.config/trial/firefox.log" "$HOME/out/" || true
  kill %1
  exit "$code"
fi

target=$(realpath "$1") stage=$(realpath "$2") app=${3:-firefox} out=${4:-}
here=$(cd "$(dirname "$0")/../.." && pwd)
source=$(cd "$here/../.." && pwd)
# Inside of the build, because a virtual screen sees nothing else of yours but the repository, and that one is sent to the build server.
files=$(mktemp -d "$stage/room.XXXXXX")
trap 'rm -rf "$files"' EXIT
mkdir -p "$files/bin/here/examples" "$files/etc/policies" "$files/etc/doma"
cp "$target/debug/doma-keys-firefox" "$target/debug/examples/try" "$files/bin/"
cp -r "$here/examples/pages" "$files/bin/here/examples/"
for what in messenger trial; do
  nix build --impure --out-link "$files/$what" -f "$here/examples/room/trial.nix" "$what" --arg files "$files/bin" --arg source "$source"
done
"$files/bin/try" pack "$here/addon" "$files/etc/doma/keys.xpi"
cat >"$files/etc/doma/keys.json" <<END
{"name": "os.doma.keys", "description": "Doma Keys", "path": "$(realpath "$files/messenger")/bin/doma-keys-firefox", "type": "stdio", "allowed_extensions": ["keys@doma.os"]}
END
cat >"$files/etc/policies/policies.json" <<END
{"policies": {"DisableTelemetry": true, "OfferToSaveLoginsDefault": false, "DontCheckDefaultBrowser": true, "SkipTermsOfUse": true,
  "UserMessaging": {"SkipOnboarding": true},
  "ExtensionSettings": {"keys@doma.os": {"installation_mode": "normal_installed", "install_url": "file:///etc/firefox/doma/keys.xpi", "private_browsing": true, "default_area": "navbar"}},
  "Preferences": {"xpinstall.signatures.required": {"Value": false, "Status": "default", "Type": "boolean"}}}}
END
code=0
"$source/tests/run-screen.sh" --keep "$stage" -- bash "$here/examples/room/room.sh" --inside "$files" "$app" 2>"$files/said" || code=$?
cat "$files/said" >&2
kept=$(sed -n 's/^Its files are in //p' "$files/said")
if [ -n "$kept" ]; then
  [ -z "$out" ] || { mkdir -p "$out"; cp "$kept"/home/out/* "$kept/log" "$out/"; }
  chmod -R u+rwX "$kept"; rm -rf "$kept"
fi
exit "$code"
