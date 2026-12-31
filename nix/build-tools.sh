#!/usr/bin/env bash
# Check that a computer that turns on Build server only downloads. The first start puts the tools of nix/build-tools.nix
# together, and Nix compiles each part that cache.nixos.org doesn't have. This only works the tools out and asks for their
# parts. It downloads and builds none of them. `nix/programs.sh --check` runs it before a push of main.
set -euo pipefail

fail() { echo "build tools: $*" >&2; exit 1; }
case "$#:${1:-}:${2:-}" in
  1:--check:) ref=HEAD ;;
  3:--check:--commit) ref=$3 ;;
  *) echo "usage: nix/build-tools.sh --check [--commit COMMIT]" >&2; exit 2 ;;
esac
cd "$(dirname "$0")/.."
commit=$(git rev-parse --verify --end-of-options "$ref^{commit}")
work=$(mktemp --directory)
trap 'rm -rf "${work:?}"' EXIT

# What the tools are put together from, and then where Nix would look for each of these. A list in another form, or an empty
# one, never counts as fine.
tests/nix.sh derivation show "git+file://$PWD?rev=$commit#packages.x86_64-linux.build-server-tools" < /dev/null > "$work/tools"
jq -er '.derivations | to_entries | select(length == 1) | .[0].value.inputs.drvs | to_entries | select(length > 0)[]
  | "/nix/store/\(.key)^\(.value.outputs | select(length > 0) | join(","))"' "$work/tools" > "$work/needs" ||
  fail "can't read what the tools are made of"
mapfile -t needs < "$work/needs"
tests/nix.sh derivation show "${needs[@]%^*}" < /dev/null > "$work/parts"
jq -er --rawfile needs "$work/needs" '.derivations as $all | $needs | split("\n")[] | select(length > 0)
  | ltrimstr("/nix/store/") | split("^") | .[0] as $part | .[1] | split(",")[]
  | $all[$part].outputs[.].path | select(test("^[0-9a-z]{32}-"))' "$work/parts" > "$work/paths" ||
  fail "can't read where the parts of the tools are"
[ "$(wc -l < "$work/paths")" -ge "${#needs[@]}" ] || fail "some parts of the tools have no place"

# The cache has a package only together with everything that it needs.
while IFS= read -r path; do
  printf 'url = "https://cache.nixos.org/%s.narinfo"\noutput = "/dev/null"\n' "${path%%-*}"
done < "$work/paths" > "$work/requests"
curl --silent --show-error --retry 3 --parallel --head --write-out '%{http_code} %{url}\n' --config "$work/requests" > "$work/answers"
missing=()
while read -r answer url; do
  name=$(grep --fixed-strings -- "$(basename "$url" .narinfo)-" "$work/paths")
  case "$answer" in
    200) ;;
    403 | 404) missing+=("${name#*-}") ;;
    *) fail "cache.nixos.org gave no answer about ${name#*-}: $answer" ;;
  esac
done < "$work/answers"
[ "$(wc -l < "$work/answers")" = "$(wc -l < "$work/paths")" ] || fail "cache.nixos.org left out an answer"
[ ${#missing[@]} = 0 ] || fail "each computer that turns on Build server would compile ${missing[*]}. See docs/DEVELOPMENT.md, When Rust moves."
echo "build tools: cache.nixos.org has all $(wc -l < "$work/paths") parts for ${commit:0:7}." >&2
