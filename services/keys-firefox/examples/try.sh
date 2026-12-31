#!/usr/bin/env bash
# The whole way from a click in Firefox to Doma Keys and back, on a virtual screen: try.sh TARGET STAGE [OUT]
#
#   TARGET   where cargo compiled, after `cargo build -p doma-keys-firefox --bins --examples`
#   STAGE    a build of Doma, as tests/stage.sh makes it
#   OUT      a folder for pictures and the log
#
# It takes the normal Firefox of nixpkgs, which gets the add-on as in Doma, without a signature of Mozilla (`nix/modules/firefox.nix`). With
# DRIVEN=1, a program controls that Firefox, and it gets nothing. With WITHOUT=1, there is no Doma Keys either. ONLY=passkeys leaves out the rest.
# ONLY=starts ends Firefox and starts it again, also with a loader that is broken on purpose, see starts.rs.
# ONLY=app and ONLY=op are a day with 1Password on the phone, see one_password.rs.
# SCREEN=1280x800*1.5 is another display.
# With SHOP=1, the site is https://shop.example instead of one without encryption on this computer.
set -euo pipefail
here=$(cd "$(dirname "$0")/.." && pwd)
source=$(cd "$here/../.." && pwd)
[ -z "${WITHOUT:-}" ] || export DRIVEN=1

if [ "${1:-}" = --inside ]; then
  files=$2 firefox=$3 out=$HOME/out
  own=$HOME/.config/trial
  mkdir -p "$own" "$HOME/.mozilla/native-messaging-hosts" "$out"
  ln -s /etc/firefox/doma/keys.json "$HOME/.mozilla/native-messaging-hosts/os.doma.keys.json"
  [ -z "${SHOP:-}" ] || export SHOP="$files/bin/stunnel $files/shop.both"
  # Of its own, because `starts.rs` changes it.
  cp -r "$files/etc" "$own/etc"
  bwrap --dev-bind / / --tmpfs /etc/firefox --ro-bind "$own/etc" /etc/firefox \
    "$files/bin/try" inside "$firefox" "$own/control" ${DRIVEN:+driven} &
  code=0
  timeout 1200 "$files/bin/try" check "$own/control" "$out" || code=$?
  [ "$code" = 0 ] || tail -n 20 "$own"/*.log
  kill %1
  exit "$code"
fi

target=$(realpath "$1") stage=$(realpath "$2") out=${3:-}
# Inside of the build, because a virtual screen sees nothing else of yours but the repository, and that one is sent to the build server.
files=$(mktemp -d "$stage/try.XXXXXX")
trap 'rm -rf "$files"' EXIT
mkdir -p "$files/bin" "$files/etc/policies" "$files/etc/doma"
cp "$target/debug/doma-keys-firefox" "$target/debug/examples/try" "$files/bin/"
export HERE=$here MESSENGER=$files/bin/doma-keys-firefox
firefox=$(nix build --no-link --print-out-paths --inputs-from "$source" nixpkgs#firefox)/bin/firefox
cp -r "$here/addon" "$files/etc/doma/addon-1"
ln -s addon-1 "$files/etc/doma/addon"
cp "$here/loader/loader.js" "$files/etc/mozilla.cfg"
cat >"$files/etc/doma/keys.json" <<END
{"name": "os.doma.keys", "description": "Doma Keys", "path": "$MESSENGER", "type": "stdio", "allowed_extensions": ["keys@doma.os"]}
END
# With Doma's look, where this computer has it.
own=/etc/firefox/policies/policies.json
[ -f "$own" ] || { own=$files/none.json; echo '{"policies": {}}' >"$own"; }
[ ! -d /etc/firefox/doma ] || cp -rLn --no-preserve=mode /etc/firefox/doma/. "$files/etc/doma/"
cat >"$files/more.json" <<END
{"policies": {"DisableTelemetry": true, "DontCheckDefaultBrowser": true, "SkipTermsOfUse": true,
  "UserMessaging": {"SkipOnboarding": true},
  "Extensions": {"Locked": ["keys@doma.os"]},
  "ExtensionSettings": {"keys@doma.os": {"private_browsing": true, "default_area": "navbar"}},
  "Certificates": {"Install": ["/etc/firefox/doma/shop.pem"]}}}
END
jq -s '.[0] * .[1]' "$own" "$files/more.json" >"$files/etc/policies/policies.json"
if [ -n "${SHOP:-}" ]; then
  # An encrypted site with a name of its own, on this computer only.
  tunnel=$(nix build --no-link --print-out-paths --inputs-from "$source" 'nixpkgs#stunnel^out')/bin/stunnel
  echo subjectAltName=DNS:shop.example >"$files/names"
  nix shell --inputs-from "$source" nixpkgs#openssl -c sh -e -c '
    openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=Made up" -keyout "$1/own.key" -out "$1/etc/doma/shop.pem"
    openssl req -newkey rsa:2048 -nodes -subj /CN=shop.example -keyout "$1/shop.key" -out "$1/shop.csr"
    openssl x509 -req -days 2 -in "$1/shop.csr" -CA "$1/etc/doma/shop.pem" -CAkey "$1/own.key" -extfile "$1/names" -out "$1/shop.crt"
  ' _ "$files" 2>"$files/said"
  cat "$files/shop.key" "$files/shop.crt" >"$files/shop.both"
  ln -s "$tunnel" "$files/bin/stunnel"
fi
code=0
"$source/tests/run-screen.sh" --keep ${SCREEN:+--display "$SCREEN"} "$stage" -- env HERE="$HERE" MESSENGER="$MESSENGER" ${DRIVEN:+DRIVEN=1} ${WITHOUT:+WITHOUT=1} ${ONLY:+ONLY=$ONLY} ${SHOP:+SHOP=1} \
  bash "$here/examples/try.sh" --inside "$files" "$firefox" 2>"$files/said" || code=$?
cat "$files/said" >&2
kept=$(sed -n 's/^Its files are in //p' "$files/said")
if [ -n "$kept" ]; then
  [ -z "$out" ] || { mkdir -p "$out"; cp -r "$kept/home/out/." "$kept/log" "$out/"; }
  chmod -R u+rwX "$kept"; rm -rf "$kept"
fi
exit "$code"
