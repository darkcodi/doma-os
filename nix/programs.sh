#!/usr/bin/env bash
# Packs the finished programs of a commit, so that an update downloads them instead of compiling all of Doma on a laptop.
#
#   tests/queue.sh nix/programs.sh /tmp/programs                      # The last commit
#   tests/queue.sh nix/programs.sh --commit 9f6a9fc /tmp/programs     # Another one
#   tests/queue.sh nix/programs.sh --upload /tmp/programs             # And adds them on GitHub to those of main
#   tests/queue.sh nix/programs.sh --upload --release /tmp/programs   # Or to those of the releases
#
# The folder is a package cache for Nix: `nix-cache-info`, and two files for each path of the store that
# cache.nixos.org doesn't have. It has no folders in it, because the files of a release can't have any. Nothing is signed:
# whoever can change the files on GitHub can change the source as well.
#
# On GitHub they are in two entries on the Releases page of the repository in nix/repository.nix. What is in
# `programs-releases` stays for good. In `programs-main`, every upload deletes what is older than 60 days, unless this
# commit or something younger needs it. Upload before you push (docs/DEVELOPMENT.md, "Finished programs").
set -euo pipefail

usage() { sed -n '2,7s/^# \{0,1\}//p' "$0" >&2; exit 2; }
commit=HEAD entry=programs-main upload='' folder=''
while [ $# -gt 0 ]; do
  case $1 in
    --commit) commit=${2:?}; shift ;;
    --upload) upload=1 ;;
    --release) entry=programs-releases ;;
    -*) usage ;;
    *) [ -z "$folder" ] || usage; folder=$1 ;;
  esac
  shift
done
[ -n "$folder" ] || usage
[ -n "$upload" ] || [ "$entry" = programs-main ] || usage

source=$(realpath "$(dirname "$0")/..")
nix() { (cd "$source" && tests/nix.sh "$@"); }
commit=$(git -C "$source" rev-parse --verify --end-of-options "$commit^{commit}")
mkdir -p "$folder"
folder=$(realpath "$folder")
printf 'StoreDir: /nix/store\nWantMassQuery: 0\nPriority: 50\n' > "$folder/nix-cache-info"

list=$(nix build --no-link --print-out-paths "git+file://$source?rev=$commit#packages.$(uname -m)-linux.finished")
paths=$(nix path-info --recursive --json --json-format 1 "$list")

# What came from cache.nixos.org is signed by it. The rest was made here, but may still be there as well.
made=$(jq --raw-output --arg list "$list" 'to_entries[]
  | select(.key != $list and ([.value.signatures[]? | startswith("cache.nixos.org-1:")] | any | not)) | .key' \
  <<< "$paths")
names=()
while read -r path; do
  [ -n "$path" ] || continue
  hash=$(basename "$path" | cut -c1-32)
  if [ -e "$folder/$hash.narinfo" ]; then names+=("$hash.narinfo"); continue; fi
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
  names+=("$hash.narinfo")
done <<< "$made"
echo "programs: ${#names[@]} paths, $(du -sh "$folder" | cut -f1) in $folder" >&2
[ -n "$upload" ] && [ ${#names[@]} -gt 0 ] || exit 0

repository=$(nix eval --raw --file "$source/nix/repository.nix")
release() { gh release "$1" "$entry" --repo "$repository" "${@:2}"; }
notes="Computers with Doma download these files by themselves, so that nobody has to compile Doma. This isn't a version of \
Doma, and there is nothing here to install. Get Doma from \
[its newest release](https://github.com/$repository/releases/latest) instead."
case $entry in
  programs-main) title="Finished programs of the main branch (not a version of Doma)" ;;
  *) title="Finished programs of the releases (not a version of Doma)" ;;
esac
release view > /dev/null 2>&1 || release create --prerelease --latest=false --title "$title" --notes "$notes"

cd "$folder"
work=$(mktemp --directory)
trap 'rm -rf "${work:?}"' EXIT
there() { release view --json assets | jq .assets; }
delete() {
  while IFS=$'\t' read -r name why; do
    echo "programs: deletes $name, $why" >&2
    release delete-asset "$name" --yes < /dev/null
  done
}

# Deletes what was uploaded more than so many days ago. What this commit or something younger needs stays.
clear_away() {
  local infos
  there > "$work/files"
  jq --raw-output '.[] | select(.state != "uploaded") | [.name, "whose upload broke off"] | @tsv' "$work/files" | delete
  infos=$(mktemp --directory --tmpdir="$work")
  release download --pattern '*.narinfo' --dir "$infos"
  (cd "$infos" && jq --null-input --raw-input --raw-output --slurpfile files "$work/files" --argjson days "$1" '
    (reduce inputs as $line ({}; ($line | split(": ")) as $said | .[input_filename][$said[0]] = $said[1])) as $infos
    | ($files[0] | map(select(.state == "uploaded") | {key: .name, value: .}) | from_entries) as $files
    | (now - $days * 86400 | floor | todate) as $since
    | def and_what_they_need:
        (map(., ($infos[.].References // "" | split(" ")[] | .[:32] + ".narinfo" | select($infos[.]))) | unique) as $all
        | if $all == . then . else $all | and_what_they_need end;
    ($infos | keys) as $names
    # Without all of them, a program that somebody needs would look as if nobody did.
    | if $names != [$files | keys[] | select(endswith(".narinfo"))] then error("not every .narinfo was there") else . end
    | ($names | map(select(IN($ARGS.positional[]) or $files[.].createdAt > $since)) | and_what_they_need) as $stay
    | ($stay | map($infos[.].URL)) as $programs
    | (($names - $stay)[] | [., "\($infos[.].StorePath), uploaded \($files[.].createdAt)"]),
      ($files | keys[] | select(endswith(".nar.zst") and (IN($programs[]) | not))
        | [., "\($files[.].size / 1e5 | ceil / 10) MB that nothing names"])
    | @tsv' *.narinfo --args "${names[@]}") | delete
}

# GitHub takes 1000 files. A path has two, and there is `nix-cache-info`.
full() { [ "$(there | jq length)" -gt $((999 - 2 * ${#names[@]})) ]; }
days=60
while full; do
  if [ "$entry" != programs-main ] || [ "$days" -eq 0 ]; then
    echo "programs: $entry is full, because GitHub takes only 1000 files. Nothing was added." >&2
    exit 1
  fi
  days=$((days / 2))
  clear_away "$days"
done

# Whatever is missing there. A file whose upload broke off is replaced.
whole=$(there | jq --raw-output '.[] | select(.state == "uploaded") | .name')
missing() { ! grep --quiet --line-regexp --fixed-strings "$1" <<< "$whole"; }
upload() { [ $# -eq 0 ] || release upload --clobber "$@"; }
programs=() infos=()
for name in "${names[@]}"; do
  missing "$name" || continue
  infos+=("$name")
  program=$(sed -n 's/^URL: //p' "$name")
  # Two paths can have the same content.
  if missing "$program"; then programs+=("$program"); whole+=$'\n'$program; fi
done
if missing nix-cache-info; then infos+=(nix-cache-info); fi
# The programs go first. Nobody may read about one that isn't there yet.
upload "${programs[@]}"
upload "${infos[@]}"
echo "programs: added ${#programs[@]} programs to $entry of $repository" >&2
[ "$entry" != programs-main ] || clear_away 60
