#!/usr/bin/env bash
# Puts a Doma build together without Nix: tests/stage.sh TARGET STAGE [PROGRAM…]
#
#   TARGET    where cargo compiles, such as target
#   STAGE     the build: a folder with bin/ and share/, as nix/package.nix makes it. Replaced if it is there already
#   PROGRAM   only these, such as doma-explorer. Without any, all of them
#
# It compiles in the dev profile, or for measurements in the release profile with DOMA_RELEASE=1, and copies the programs, so a session can run from STAGE while the next build is under way.
# A release build believes no variable for tests, so its virtual screen has no Doma Keys and no made-up devices.
# On top of the real package, it has doma-fake, and the bus of a virtual screen finds that in place of the helpers that run
# as root. Its app catalog is a small one, made from the recorded package list in crates/updates/tests. DOMA_CATALOG can name
# the whole one, which only Nix makes (nix/catalog). The folder app-pictures beside it comes along.
#
# Programs that nobody has written yet are named and left out. If one doesn't compile, the one from the last stage stays, so
# that a session still starts, and this ends with 1.
set -euo pipefail

if [ $# -lt 2 ]; then
  sed -n '2,/^set /{/^#/s/^# \{0,1\}//p}' "$0" >&2
  exit 2
fi
repository=$(cd "$(dirname "$0")/.." && pwd)
target=$(realpath -m "$1")
stage=$(realpath -m "$2")
shift 2

for tool in cargo jq; do
  command -v "$tool" >/dev/null || { echo "tests/stage.sh needs $tool." >&2; exit 2; }
done
# A slip of the fingers must not delete a folder with something else in it.
if [ -e "$stage" ] && [ ! -f "$stage/share/doma/session.toml" ] && [ -n "$(ls -A "$stage" 2>/dev/null || echo file)" ]; then
  echo "$stage is there already and isn't a Doma build. Choose another place." >&2
  exit 2
fi

cd "$repository"

# In a task the launcher is mounted as cargo itself. Outside it the real Cargo
# can come first again, e.g. when a caller sets PATH. Keep the queue's choice
# for the build and both generators, even if settings change along the way.
builder=cargo
if [ -z "${DOMA_BUILD_CHANNEL:-}" ] && [ "${DOMA_BUILD_LOCAL:-}" != 1 ]; then
  if [ "${DOMA_BUILD_REMOTE:-}" = 1 ] || { command -v doma-build-server >/dev/null && doma-build-server active; }; then
    command -v doma-cargo >/dev/null || { echo "Remote builds need doma-cargo." >&2; exit 101; }
    builder=doma-cargo
    export DOMA_BUILD_REMOTE=1
  elif [ "$?" != 1 ]; then
    exit 101
  fi
fi

# --- What there is to build ---------------------------------------------------------------------------------------------

# Every program in apps, services, cli and compositor, as in nix/package.nix, and the stand-ins for tests. One line each:
# package, program, main file.
programs=$(cargo metadata --no-deps --format-version 1 | jq -r --arg root "$repository/" '
  .packages[] | .name as $package | (.manifest_path | ltrimstr($root)) as $manifest
  | select($manifest | test("^(apps|services)/|^(cli|compositor|crates/fakes)/"))
  | .targets[] | select(.kind | index("bin"))
  # greetd does its job.
  | select(.name != "doma-login-service")
  | [$package, .name, .src_path] | @tsv')

wanted=" $* "
packages=()
names=()
unwritten=()
while IFS=$'\t' read -r package name main; do
  if [ $# -gt 0 ] && [[ $wanted != *" $name "* ]]; then continue; fi
  # It would end at once, and the session would take that for a part that works.
  if grep -qx 'fn main() {}' "$main"; then
    unwritten+=("$name")
    continue
  fi
  names+=("$name")
  packages+=(--package "$package")
done <<<"$programs"
for name in "$@"; do
  if ! grep -q $'\t'"$name"$'\t' <<<"$programs"; then
    echo "There is no program $name. These are there:" >&2
    cut -f 2 <<<"$programs" | paste -sd ' ' | fold -s -w 100 >&2
    exit 2
  fi
done
if [ ${#names[@]} -eq 0 ]; then
  echo "Nobody has written ${unwritten[*]} yet, so there is nothing to build." >&2
  exit 1
fi

# --- Building -----------------------------------------------------------------------------------------------------------

new=$(mktemp -d "$(dirname "$stage")/.stage.XXXXXX" 2>/dev/null) || {
  mkdir -p "$(dirname "$stage")"
  new=$(mktemp -d "$(dirname "$stage")/.stage.XXXXXX")
}
trap 'rm -rf "$new"' EXIT
chmod 755 "$new"
mkdir -p "$new/bin" "$new/share/doma" "$new/share/dbus-1/services"

# What `doma-room` starts. A Doma system has them beside its other parts (nix/modules/rooms.nix), and a virtual screen finds them here.
for tool in bwrap xdg-dbus-proxy xwayland-satellite; do
  if found=$(command -v "$tool"); then ln -s "$(realpath "$found")" "$new/bin/$tool"; fi
done

# On a virtual screen, the lock screen asks this one for the password instead of PAM.
examples=()
[[ " ${names[*]} " != *" doma-lock "* ]] || examples=(--example fake-checker)

release=()
[ -z "${DOMA_RELEASE:-}" ] || release=(--release)

# cargo says itself which files it has made, so nothing old from an earlier build gets in.
compiled=yes
"$builder" build "${release[@]}" --keep-going --target-dir "$target" --message-format json-render-diagnostics "${packages[@]}" --bins "${examples[@]}" \
  >"$new/messages" || compiled=no
while IFS=$'\t' read -r name file; do
  if [ "$name" = fake-checker ]; then
    mkdir -p "$new/bin/examples"
    cp --reflink=auto "$file" "$new/bin/examples/$name"
  fi
  [[ " ${names[*]} " == *" $name "* ]] || continue
  # On Btrfs and XFS, such a copy takes neither time nor space.
  cp --reflink=auto "$file" "$new/bin/$name"
done < <(jq -r 'select(.reason == "compiler-artifact" and .executable != null) | [.target.name, .executable] | @tsv' "$new/messages")
rm "$new/messages"

broken=()
old=()
for name in "${names[@]}"; do
  if [ -x "$new/bin/$name" ]; then continue; fi
  if [ -x "$stage/bin/$name" ]; then
    cp --reflink=auto "$stage/bin/$name" "$new/bin/$name"
    old+=("$name")
  else
    broken+=("$name")
  fi
done

# --- What is beside the programs ----------------------------------------------------------------------------------------

cp --reflink=auto -r crates/look/assets "$new/share/doma/look"
ln -s look/wallpapers "$new/share/doma/wallpapers"
"$builder" run --quiet "${release[@]}" --target-dir "$target" --package doma-tunes -- write "$new/share/doma/sounds"
cp services/session-manager/session.toml "$new/share/doma/session.toml"
cp crates/profile/tests/data/schema.json "$new/share/doma/schema.json"
mkdir -p "$new/share/applications"
cp apps/terminal/data/terminal.desktop apps/notepad/data/notepad.desktop apps/paint/data/paint.desktop apps/viewer/data/viewer.desktop "$new/share/applications/"
if [ -f services/portal/data/doma.portal ]; then
  mkdir -p "$new/share/xdg-desktop-portal/portals"
  cp services/portal/data/doma.portal "$new/share/xdg-desktop-portal/portals/"
  cp services/portal/data/doma-portals.conf "$new/share/xdg-desktop-portal/"
fi
missing=()
if [ -n "${DOMA_CATALOG:-}" ]; then
  cp --reflink=auto "$DOMA_CATALOG" "$new/share/doma/catalog.bin"
  # Nix keeps the pictures of the apps beside it.
  pictures=$(dirname "$DOMA_CATALOG")/app-pictures
  [ ! -d "$pictures" ] || cp --reflink=auto --no-preserve=mode -r "$pictures" "$new/share/doma/app-pictures"
else
  recorded=crates/updates/tests/data
  # It says which well-known apps aren't in the recorded list. That matters only if it fails.
  "$builder" run --quiet "${release[@]}" --target-dir "$target" --package doma-updates --features make --bin doma-catalog -- make \
    --packages $recorded/packages-new.json --appstream $recorded/appstream.xml \
    --revision 0000000000000000000000000000000000000000 --time 1766000000 --out "$new/share/doma/catalog.bin" >"$new/messages" 2>&1 || {
    cat "$new/messages" >&2
    missing+=("the app catalog. See above")
  }
  rm "$new/messages"
fi

# What the session's bus starts when somebody asks for it: the same names as `onDemand` in nix/package.nix, then those of the
# stand-ins, which take the place of the prompt.
service() { # bus name, program with arguments
  local program=${2%% *} arguments=
  [ "$program" = "$2" ] || arguments=" ${2#* }"
  [ -x "$new/bin/$program" ] || return 0
  cat >"$new/share/dbus-1/services/$1.service" <<EOF
[D-BUS Service]
Name=$1
Exec="$stage/bin/$program"$arguments
SystemdService=$program.service
EOF
}
service os.doma.Profile doma-profile-service
service os.doma.Confirm doma-confirm
service os.doma.Permissions doma-permission-service
service os.doma.Ask doma-ask
service org.freedesktop.Notifications doma-notifications
service org.freedesktop.impl.portal.desktop.doma doma-portal
if [ -x "$new/bin/doma-fake" ]; then
  for file in crates/fakes/data/*.service; do
    sed "s|^Exec=doma-fake|Exec=\"$stage/bin/doma-fake\"|" "$file" >"$new/share/dbus-1/services/${file##*/}"
  done
fi

# --- In place, in one step ----------------------------------------------------------------------------------------------

# A session that runs from the old one keeps its programs, because their files stay until it ends.
if [ -e "$stage" ]; then
  before=$(mktemp -d "$(dirname "$stage")/.stage.XXXXXX")
  trap 'rm -rf "$new" "$before"' EXIT
  mv -T "$stage" "$before"
fi
mv -T "$new" "$stage"

list() { local IFS=,; sed 's/,/, /g' <<<"$*"; }
echo "$stage has $(ls "$stage/bin" | wc -l) programs."
[ ${#unwritten[@]} -eq 0 ] || echo "Not written yet: $(list "${unwritten[@]}")."
[ ${#missing[@]} -eq 0 ] || echo "Not in it: ${missing[*]}."
[ ${#old[@]} -eq 0 ] || echo "Doesn't compile, so it is still the last one: $(list "${old[@]}"). See above." >&2
[ ${#broken[@]} -eq 0 ] || echo "Doesn't compile, and is missing: $(list "${broken[@]}"). See above." >&2
[ "$compiled" = yes ]
