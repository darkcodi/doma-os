#!/usr/bin/env bash
# Packs the finished programs of a commit, so that an update downloads them instead of compiling all of Doma on a laptop.
#
#   tests/queue.sh nix/programs.sh /tmp/programs                      # The last commit
#   tests/queue.sh nix/programs.sh --commit 9f6a9fc /tmp/programs     # Another one
#   tests/queue.sh nix/programs.sh --nixpkgs REVISION /tmp/programs   # With other packages than those in flake.lock
#   tests/queue.sh nix/programs.sh --upload /tmp/programs             # And adds them to the release on GitHub
#
# The folder is a package cache for Nix: `nix-cache-info`, and two files for each path of the store that
# cache.nixos.org doesn't have. It has no folders in it, because the files of a release can't have any. The release is
# called `programs`, and it is in the repository of nix/repository.nix. Nothing is signed: whoever can change the
# release can change the source as well.
#
# A program only fits computers with the same packages, down to the last library. After an update of nixpkgs, somebody has
# to pack again with --nixpkgs.
set -euo pipefail

usage() { sed -n '2,8s/^# \{0,1\}//p' "$0" >&2; exit 2; }
commit=HEAD nixpkgs='' upload='' folder=''
while [ $# -gt 0 ]; do
  case $1 in
    --commit) commit=${2:?}; shift ;;
    --nixpkgs) nixpkgs=${2:?}; shift ;;
    --upload) upload=1 ;;
    -*) usage ;;
    *) [ -z "$folder" ] || usage; folder=$1 ;;
  esac
  shift
done
[ -n "$folder" ] || usage

source=$(realpath "$(dirname "$0")/..")
nix() { (cd "$source" && tests/nix.sh "$@"); }
commit=$(git -C "$source" rev-parse --verify --end-of-options "$commit^{commit}")
mkdir -p "$folder"
folder=$(realpath "$folder")
printf 'StoreDir: /nix/store\nWantMassQuery: 0\nPriority: 50\n' > "$folder/nix-cache-info"

options=()
[ -z "$nixpkgs" ] || options+=(--override-input nixpkgs "github:NixOS/nixpkgs/$nixpkgs")
list=$(nix build --no-link --print-out-paths "${options[@]}" \
  "git+file://$source?rev=$commit#packages.$(uname -m)-linux.finished")
paths=$(nix path-info --recursive --json --json-format 1 "$list")

# What came from cache.nixos.org is signed by it. The rest was made here, but may still be there as well.
jq --raw-output --arg list "$list" 'to_entries[]
  | select(.key != $list and ([.value.signatures[]? | startswith("cache.nixos.org-1:")] | any | not)) | .key' \
  <<< "$paths" | while read -r path; do
  hash=$(basename "$path" | cut -c1-32)
  [ ! -e "$folder/$hash.narinfo" ] || continue
  known=$(curl --silent --head --output /dev/null --write-out '%{http_code}' --retry 3 \
    "https://cache.nixos.org/$hash.narinfo")
  case $known in
    200) continue ;;
    404) echo "programs: $path" >&2 ;;
    *) echo "programs: cache.nixos.org doesn't say whether it has $path" >&2; exit 1 ;;
  esac
  nix store dump-path "$path" < /dev/null | zstd --quiet --force -19 --threads=0 -o "$folder/new"
  # Named by its content. A program that is made twice isn't always the same, and its two files have to fit together.
  packed=$(sha256sum "$folder/new" | cut -d' ' -f1)
  size=$(stat --format %s "$folder/new")
  mv "$folder/new" "$folder/$packed.nar.zst"
  jq --raw-output --arg path "$path" --arg packed "$packed" --arg size "$size" '
    def name: ltrimstr("/nix/store/");
    .[$path] | "StorePath: \($path)", "URL: \($packed).nar.zst", "Compression: zstd",
      "FileHash: sha256:\($packed)", "FileSize: \($size)", "NarHash: \(.narHash)", "NarSize: \(.narSize)",
      "References: \([.references[] | name] | join(" "))",
      (.deriver // empty | "Deriver: \(name)"), (.ca // empty | "CA: \(.)")' <<< "$paths" > "$folder/new"
  mv "$folder/new" "$folder/$hash.narinfo"
done
echo "programs: $(find "$folder" -name '*.narinfo' | wc -l) paths, $(du -sh "$folder" | cut -f1) in $folder" >&2
[ -n "$upload" ] || exit 0

repository=$(nix eval --raw --file "$source/nix/repository.nix")
gh release view programs --repo "$repository" > /dev/null 2>&1 ||
  gh release create programs --repo "$repository" --prerelease --latest=false --title "Finished programs" \
    --notes "Computers with Doma download these by themselves. This isn't a version of Doma."
there=$(gh release view programs --repo "$repository" --json assets --jq '.assets[].name')
missing() { ! grep --quiet --line-regexp --fixed-strings "$1" <<< "$there"; }
programs=() names=()
cd "$folder"
for name in *.narinfo; do
  missing "$name" || continue
  names+=("$name")
  program=$(sed -n 's/^URL: //p' "$name")
  if missing "$program"; then programs+=("$program"); fi
done
if missing nix-cache-info; then names+=(nix-cache-info); fi
# The programs go first. Nobody may read about one that isn't there yet.
[ ${#programs[@]} -eq 0 ] || gh release upload programs --repo "$repository" "${programs[@]}"
[ ${#names[@]} -eq 0 ] || gh release upload programs --repo "$repository" "${names[@]}"
echo "programs: added ${#programs[@]} programs to $repository" >&2
