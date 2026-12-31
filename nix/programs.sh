#!/usr/bin/env bash
# Packs the finished programs of a commit, so that an update downloads them instead of compiling all of Doma on a laptop.
#
#   tests/queue.sh nix/programs.sh /tmp/programs                      # The last commit
#   tests/queue.sh nix/programs.sh --commit 9f6a9fc /tmp/programs     # Another one
#   tests/queue.sh nix/programs.sh --upload /tmp/programs             # And adds them on GitHub to those of main
#   tests/queue.sh nix/programs.sh --upload --release /tmp/programs   # Or to those of the releases
#   nix/programs.sh --check                                           # Before every push of main. Takes some seconds
#
# The folder is a package cache for Nix: `nix-cache-info`, and two files for each path of the store that
# cache.nixos.org doesn't have. It has no folders in it, because the files of a release can't have any. Nothing is signed.
# Instead, `nix/programs.json` has the hash of each, and computers refuse any other program. It also has the size of each
# download, which Updates says before anybody clicks. Packing the last commit writes that file. Commit it before you push.
# The programs aren't made from it, so that commit has the same ones.
#
# --check compares three things and downloads no program: what the commit leads to, what its file says, and what is on
# GitHub. --upload ends with it.
#
# On GitHub they are in two entries on the Releases page of the repository in nix/repository.nix. What is in
# `programs-releases` stays for good. In `programs-main`, every upload deletes what is older than 60 days, unless this
# commit or something younger needs it. Upload before you push (docs/DEVELOPMENT.md, "Finished programs").
set -euo pipefail

usage() { sed -n '2,8s/^# \{0,1\}//p' "$0" >&2; exit 2; }
commit=HEAD entry=programs-main upload='' check='' folder=''
while [ $# -gt 0 ]; do
  case $1 in
    --commit) commit=${2:?}; shift ;;
    --upload) upload=1 ;;
    --release) entry=programs-releases ;;
    --check) check=1 ;;
    -*) usage ;;
    *) [ -z "$folder" ] || usage; folder=$1 ;;
  esac
  shift
done
if [ -n "$check" ]; then [ -z "$folder$upload" ] || usage; else [ -n "$folder" ] || usage; fi
[ -n "$upload" ] || [ "$entry" = programs-main ] || usage

source=$(realpath "$(dirname "$0")/..")
nix() { (cd "$source" && tests/nix.sh "$@"); }
commit=$(git -C "$source" rev-parse --verify --end-of-options "$commit^{commit}")
system=$(uname -m)-linux
file=nix/programs.json
repository=$(nix eval --raw --file "$source/nix/repository.nix")
work=$(mktemp --directory)
trap 'rm -rf "${work:?}"' EXIT

# Asks an entry for a file: `get programs-main/x.narinfo to`. Prints what GitHub answers, such as 200, or 000 without a
# network.
get() {
  curl --silent --location --retry 3 --output "$2" --write-out '%{http_code}' "${@:3}" \
    "https://github.com/$repository/releases/download/$1" || true
}
says() { sed -n "s/^$1: //p" "$2"; }

# A patch also needs every archive pinned at the commit being pushed. Check the
# inventory without a local stage, a compiler or downloading the archives.
check_archives() {
  local built file=nix/archives.json paths=() path bucket id tree
  local api=repos/darkcodi/doma-os/releases
  tree=$(git -C "$source" ls-tree "$commit" -- "$file")
  [ -n "$tree" ] || return 0
  git -C "$source" cat-file blob "$commit:$file" > "$work/pin"
  built=$(jq -er '.source | select(test("^[a-f0-9]{40}$"))' "$work/pin") || {
    echo "programs: invalid source commit in $file" >&2; exit 1
  }
  git -C "$source" merge-base --is-ancestor "$built" "$commit" || {
    echo "programs: $built must be an ancestor of $commit. Fetch the full history if this copy is shallow." >&2; exit 1
  }
  git -C "$source" cat-file blob "$commit:tools/programs/metadata.txt" > "$work/metadata"
  while IFS= read -r path; do paths+=(":(top,exclude,literal)$path"); done < "$work/metadata"
  git -C "$source" diff --quiet --no-ext-diff "$built" "$commit" -- "${paths[@]}" || {
    echo "programs: sources changed after packing $file. Prepare the archives again." >&2; exit 1
  }
  jq -r '.programs | map(.bucket) | unique[]' "$work/pin" > "$work/buckets"
  while IFS= read -r bucket; do
    [[ $bucket =~ ^programs(-([2-9]|[1-9][0-9]+))?$ ]] || { echo "programs: invalid archive bucket" >&2; exit 1; }
    id=$(gh api --hostname github.com "$api/tags/$bucket" | jq -er --arg bucket "$bucket" '
      select(.tag_name == $bucket and .draft == false) | .id | select(type == "number")')
    gh api --hostname github.com --paginate --slurp "$api/$id/assets?per_page=100" |
      jq -e --arg bucket "$bucket" --slurpfile pin "$work/pin" '
        add as $assets | all($pin[0].programs[] | select(.bucket == $bucket);
          . as $p | [$assets[] | select(.name == $p.archive)] as $same |
          ($same | length) == 1 and $same[0].state == "uploaded" and
          $same[0].size == $p.fileSize and $same[0].digest == ("sha256:" + $p.sha256))' > /dev/null || {
      echo "programs: missing or incorrect archive in $bucket for $commit." >&2; exit 1
    }
  done < "$work/buckets"
}

# What a computer would get for this commit, asked in the same order.
check() {
  local listed needed path hash wanted from answer program found good=1
  wrong() { echo "programs: $*" >&2; good=''; }
  if ! listed=$(git -C "$source" show "$commit:$file" 2> /dev/null); then
    wrong "commit ${commit:0:7} has no $file, so no computer could tell a wrong program from the right one."
    listed='{}' needed=''
  else
    needed=$(nix eval --raw "git+file://$source?rev=$commit#packages.$system.finished.text" < /dev/null)
  fi
  for path in $needed; do
    jq --exit-status --arg system "$system" --arg path "$path" '.[$system][$path]' <<< "$listed" > /dev/null ||
      wrong "$file of commit ${commit:0:7} doesn't name $path, so every computer would compile it."
  done
  while IFS=$'\t' read -r path wanted; do
    hash=$(basename "$path" | cut -c1-32) found=''
    for from in programs-releases programs-main; do
      answer=$(get "$from/$hash.narinfo" "$work/info")
      if [ "$answer" = 200 ]; then
        found=1
        [ "$(says NarHash "$work/info")" = "$wanted" ] || wrong "$from has another $path than $file says."
        program=$(says URL "$work/info")
        answer=$(get "$from/$program" /dev/null --head)
        [ "$answer" != 404 ] || wrong "$from names $path, but its program $program isn't there."
      fi
      case $answer in
        200 | 404) ;;
        *) echo "programs: GitHub doesn't say whether it has $path (answer $answer)." >&2; exit 1 ;;
      esac
      [ -z "$found" ] || break
    done
    [ -n "$found" ] || wrong "$path isn't on GitHub, so every computer would compile it."
  done < <(jq --raw-output --arg system "$system" '.[$system] // {} | to_entries[] | [.key, .value.narHash] | @tsv' <<< "$listed")
  if [ -z "$good" ]; then
    echo "programs: Don't push yet. Pack them, commit $file and upload them (docs/DEVELOPMENT.md, \"Finished programs\")." >&2
    exit 1
  fi
  check_archives
  echo "programs: everything that commit ${commit:0:7} needs is on GitHub, as $file says." >&2
}
if [ -n "$check" ]; then check; exit; fi

# The programs of the last commit are written into the file that lies here. An older commit has its own, which stays.
newest=''
[ "$commit" != "$(git -C "$source" rev-parse HEAD)" ] || newest=1
listed=$(if [ -n "$newest" ]; then cat "$source/$file"; else git -C "$source" show "$commit:$file"; fi 2> /dev/null) || listed='{}'
mkdir -p "$folder"
folder=$(realpath "$folder")
printf 'StoreDir: /nix/store\nWantMassQuery: 0\nPriority: 50\n' > "$folder/nix-cache-info"

list=$(nix build --no-link --print-out-paths "git+file://$source?rev=$commit#packages.$system.finished")
paths=$(nix path-info --recursive --json --json-format 1 "$list")

# What came from cache.nixos.org is signed by it. The rest was made here, but may still be there as well.
made=$(jq --raw-output --arg list "$list" 'to_entries[]
  | select(.key != $list and ([.value.signatures[]? | startswith("cache.nixos.org-1:")] | any | not)) | .key' \
  <<< "$paths")
names=()
# Gets a program that somebody else has packed: `take <hash> <its NarHash>`.
take() {
  local from program
  for from in programs-releases programs-main; do
    [ "$(get "$from/$1.narinfo" "$work/info")" = 200 ] && [ "$(says NarHash "$work/info")" = "$2" ] || continue
    program=$(says URL "$work/info")
    [ "$(get "$from/$program" "$work/program")" = 200 ] || continue
    [ "$(sha256sum "$work/program" | cut -d' ' -f1).nar.zst" = "$program" ] || continue
    mv "$work/program" "$folder/$program"
    mv "$work/info" "$folder/$1.narinfo"
    return
  done
  return 1
}
while read -r path; do
  [ -n "$path" ] || continue
  hash=$(basename "$path" | cut -c1-32)
  wanted=$(jq --raw-output --arg system "$system" --arg path "$path" '.[$system][$path].narHash // empty' <<< "$listed")
  if [ -e "$folder/$hash.narinfo" ] && [ "${wanted:-$(says NarHash "$folder/$hash.narinfo")}" = "$(says NarHash "$folder/$hash.narinfo")" ]; then
    names+=("$hash.narinfo")
    continue
  fi
  known=$(curl --silent --head --output /dev/null --write-out '%{http_code}' --retry 3 \
    "https://cache.nixos.org/$hash.narinfo")
  case $known in
    200) continue ;;
    404) echo "programs: $path" >&2 ;;
    *) echo "programs: cache.nixos.org doesn't say whether it has $path" >&2; exit 1 ;;
  esac
  # A program that is made twice isn't always the same. The first one counts, because computers have its hash already.
  if [ -n "$wanted" ] && [ "$wanted" != "$(jq --raw-output --arg path "$path" '.[$path].narHash' <<< "$paths")" ]; then
    take "$hash" "$wanted" || {
      echo "programs: this computer has made another $path than $file says, and the one it says isn't on GitHub." >&2
      echo "programs: Nothing was written. To offer the one from here, take its entry out of $file first." >&2
      exit 1
    }
    names+=("$hash.narinfo")
    continue
  fi
  nix store dump-path "$path" < /dev/null | zstd --quiet --force -19 --threads=0 -o "$folder/new"
  # Named by its content, so that its two files always fit together.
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
if [ -n "$newest" ] && [ ${#names[@]} -gt 0 ]; then
  (cd "$folder" && jq --null-input --raw-input --sort-keys --argjson listed "$listed" --arg system "$system" '
    reduce inputs as $line ({}; ($line | split(": ")) as $said | .[input_filename][$said[0]] = $said[1])
    | map({key: .StorePath,
        value: {narHash: .NarHash, narSize: (.NarSize | tonumber), fileSize: (.FileSize | tonumber)}}) | from_entries
    | $listed + {$system: .}' "${names[@]}") > "$work/listed"
  cmp --silent "$work/listed" "$source/$file" || cat "$work/listed" > "$source/$file"
  [ -z "$(git -C "$source" status --porcelain -- "$file")" ] || echo "programs: $file is new. Commit it before you push." >&2
fi
[ -n "$upload" ] && [ ${#names[@]} -gt 0 ] || exit 0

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
check
