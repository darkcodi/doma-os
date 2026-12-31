#!/usr/bin/env bash
# Check the exact commit before pushing main, and with nix/build-tools.sh the tools of the build server. No building, packing or
# writes to GitHub.
# For an old release only, give its tag explicitly, e.g. --check --commit v0.2.6.
set -euo pipefail

fail() { echo "programs: $*" >&2; exit 1; }
usage() {
  echo "usage: nix/programs.sh --check [--commit COMMIT]" >&2
  echo "Prepare with prepare-programs --all and publish with deliver. See docs/DEVELOPMENT.md, Finished programs." >&2
  exit 2
}
case "$#:${1:-}" in
  1:--check) ref=HEAD ;;
  3:--check) [ "$2" = --commit ] || usage; ref=$3 ;;
  *) usage ;;
esac
cd "$(dirname "$0")/.."
tag=''
if [[ $ref =~ ^(refs/tags/)?v([0-9]+\.[0-9]+\.[0-9]+)$ ]]; then
  tag=${BASH_REMATCH[2]}
  ref=refs/tags/v$tag
fi
commit=$(git rev-parse --verify --end-of-options "$ref^{commit}")
work=$(mktemp --directory)
trap 'rm -rf "${work:?}"' EXIT

# Only existing legacy tags refer to Nix packages in programs-releases.
# Even for these tags, never build or use temporary copies from programs-main.
check_legacy() {
  local system needed path hash wanted url
  system=$(uname -m)-linux
  git cat-file blob "$commit:nix/programs.json" > "$work/list"
  needed=$(tests/nix.sh eval --raw --option allow-import-from-derivation false \
    "git+file://$PWD?rev=$commit#packages.$system.finished.text" < /dev/null)
  [ -n "$needed" ] || fail "no finished programs at $ref"
  for path in $needed; do
    jq -e --arg system "$system" --arg path "$path" '.[$system][$path]' "$work/list" > /dev/null ||
      fail "nix/programs.json does not name $path"
  done
  jq -r --arg system "$system" '.[$system] | to_entries[] | [.key, .value.narHash] | @tsv' "$work/list" > "$work/paths"
  local from=https://github.com/darkcodi/doma-os/releases/download/programs-releases
  while IFS=$'\t' read -r path wanted; do
    hash=$(basename "$path" | cut -c1-32)
    curl --fail --silent --show-error --location --retry 3 --output "$work/info" "$from/$hash.narinfo"
    [[ -n $wanted && $(sed -n 's/^NarHash: //p' "$work/info") = "$wanted" ]] ||
      fail "programs-releases has another $path"
    url=$(sed -n 's/^URL: //p' "$work/info")
    [[ $url =~ ^[0-9a-f]{64}\.nar\.zst$ ]] || fail "bad file name for $path"
    curl --fail --silent --show-error --location --retry 3 --head --output /dev/null "$from/$url"
  done < "$work/paths"
}

pin=nix/archives.json
format=0
if [ -n "$(git ls-tree "$commit" -- "$pin")" ]; then
  git cat-file blob "$commit:$pin" > "$work/pin"
  format=$(jq -es 'select(length == 1) | .[0].format' "$work/pin") || fail "invalid $pin"
fi
if [ "$format" != 2 ]; then
  if [ -z "$tag" ] || [ -n "$(git ls-tree "$commit" -- nix/archives/artifacts.nix)" ]; then
    fail "Don't push yet. This commit needs a complete $pin. Run prepare-programs --all."
  fi
  [[ $format = 0 || $format = 1 ]] || fail "unknown archive format"
  check_legacy
  if [ "$format" = 0 ]; then echo "programs: checked $ref in programs-releases." >&2; exit; fi
fi

# Read the same recipe as the Rust packer from the commit under review. A
# missing file, an empty list or a partial manifest must never pass the hook.
if [ "$format" = 2 ]; then
  git cat-file blob "$commit:services/build-server/src/folder/recipe.rs" |
    sed -n '/^pub const PROGRAMS:/,/^\];/{s/^    "\(.*\)",/\1/p;}' > "$work/names"
  [ -s "$work/names" ] || fail "missing system program list"
else
  printf '%s\n' doma-calculator doma-mail > "$work/names"
fi
jq -e --rawfile names "$work/names" --arg tag "$tag" '
  def hash: type == "string" and test("^[0-9a-f]{64}\\z");
  def size: type == "number" and . == floor and . > 0 and . <= 536870912;
  ($names | split("\n") | map(select(length > 0))) as $linux |
  .system == "x86_64-linux" and (.source | test("^[0-9a-f]{40}\\z")) and
  (.version | test("^(0|[1-9][0-9]*)([.](0|[1-9][0-9]*)){2}\\z")) and
  ($tag == "" or .version == $tag) and
  (if .format == 2 then
    keys == ["format","programs","source","system","version"] and
    (.programs | keys) == ($linux + ["doma-boot-menu.efi"] +
      (if .version | endswith(".0") then ["doma-try"] else [] end) | sort)
  else .format == 1 and ((.programs | keys) - $linux == []) end) and
  all(.programs | to_entries[]; .key as $key | .value |
    keys == ["archive","binarySha256","bucket","fileSize","sha256","unpackedSize"] and
    (.bucket | test("^programs(-([2-9]|[1-9][0-9]+))?\\z")) and
    (.sha256 | hash) and (.binarySha256 | hash) and .archive == ($key + "-" + .sha256 + ".tar.zst") and
    (.fileSize | size) and (.unpackedSize | size))' "$work/pin" > /dev/null ||
  fail "incomplete or invalid $pin for $ref"
built=$(jq -r .source "$work/pin")
git merge-base --is-ancestor "$built" "$commit" ||
  fail "$built must be an ancestor of $commit. Fetch the full history if this copy is shallow."
git cat-file blob "$commit:tools/programs/metadata.txt" > "$work/metadata"
paths=()
if [ "$format" = 2 ]; then
  # Only removal is allowed. The pilot still needs its original cache list.
  legacy=$(git ls-tree "$commit" -- nix/programs.json)
  [ -z "$legacy" ] ||
    fail "remove nix/programs.json when committing the complete pin"
  paths+=(":(top,exclude,literal)nix/programs.json")
fi
while IFS= read -r path; do paths+=(":(top,exclude,literal)$path"); done < "$work/metadata"
git diff --quiet --no-ext-diff "$built" "$commit" -- "${paths[@]}" ||
  fail "sources changed after packing $pin. Prepare the archives again."

# Check even the files retained from older releases in their original buckets.
api=repos/darkcodi/doma-os/releases
jq -r '.programs | map(.bucket) | unique[]' "$work/pin" > "$work/buckets"
while IFS= read -r bucket; do
  id=$(gh api --hostname github.com "$api/tags/$bucket" | jq -er --arg bucket "$bucket" '
    select(.tag_name == $bucket and .draft == false) | .id | select(type == "number")')
  gh api --hostname github.com --paginate --slurp "$api/$id/assets?per_page=100" |
    jq -e --arg bucket "$bucket" --slurpfile pin "$work/pin" '
      add as $assets | all($pin[0].programs[] | select(.bucket == $bucket);
        . as $p | [$assets[] | select(.name == $p.archive)] as $same |
        ($same | length) == 1 and $same[0].state == "uploaded" and
        $same[0].size == $p.fileSize and $same[0].digest == ("sha256:" + $p.sha256))' > /dev/null ||
    fail "missing or incorrect archive in $bucket for $commit."
done < "$work/buckets"
# The tools of a build server have to be there as well, or its computer compiles them.
if [ -n "$(git ls-tree "$commit" -- nix/build-tools.nix)" ]; then nix/build-tools.sh --check --commit "$commit"; fi
echo "programs: checked every archive for ${commit:0:7} on GitHub." >&2
