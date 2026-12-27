#!/usr/bin/env bash
# Prints the names of all apps in nixpkgs that need a part of the system: their packages have files that only count from
# /run/current-system/sw, which are actions and rules for polkit, and services and policies for the system bus.
#
#   nix/catalog/needs-system.sh SOURCE-OF-NIXPKGS PACKAGES.JSON.BR
#
# update.sh calls it. No package is downloaded, because cache.nixos.org has a list of files beside each one. What it doesn't
# have, such as unfree apps, is in needs-system-by-hand.txt. Takes about 7 minutes, 3 GB of memory, and 2 GB in the folder for
# temporary files. With WORK=FOLDER, the files stay there, and another run goes on with them. Needs brotli, curl, jq and nix.
set -euo pipefail
cd "$(dirname "$0")"
nixpkgs=$1 packages=$2
if [ -n "${WORK:-}" ]; then work=$WORK; else work=$(mktemp -d); trap 'rm -rf "$work"' EXIT; fi
mkdir -p "$work/paths" "$work/lists"

evaluate() { # attribute, more arguments
  nix --extra-experimental-features nix-command eval --read-only --impure --json --file needs-system.nix \
    --argstr nixpkgs "$nixpkgs" --argstr names "$work/listed" "${@:2}" "$1"
}

# Everything that somebody would install as an app. The libraries of languages and the parts of kernels aren't.
if [ ! -s "$work/names" ]; then
  brotli --decompress --stdout "$packages" | jq -c '[.packages | keys[] | select(contains("\"") | not) | select(test(
    "^(rPackages|haskellPackages|python[0-9]*Packages|emacsPackages|typstPackages|texlivePackages|sbclPackages|vimPlugins|perl5?Packages|linuxKernel|linuxPackages.*|ocamlPackages.*|androidenv|chickenPackages_.|vscode-extensions|rubyPackages.*|akkuPackages|tree-sitter-grammars|lua.*Packages|luajitPackages|azure-cli-extensions|freebsd|openbsd|terraform-providers|hyphenDicts|dotnetCorePackages|hunspellDicts|darwin|home-assistant-.*|nltk-data|libretro|rocqPackages|php.*|cudaPackages.*|aspellDicts|lixPackageSets|kodiPackages|rocmPackages|idrisPackages|postgresql.*|coqPackages.*|nodePackages.*|beam.*|tests|minimal-bootstrap)[.]"
  ) | not)]' > "$work/listed"
  evaluate others 2> "$work/said" > "$work/others" || { cat "$work/said" >&2; exit 1; }
  jq -c -s 'add' "$work/listed" "$work/others" > "$work/names"
fi

# Where they are in the store. A part that has been worked out has a file.
cp "$work/names" "$work/listed"
total=$(jq length "$work/names")
for ((from = 0; from < total; from += 2500)); do
  [ -s "$work/paths/$from" ] && continue
  evaluate paths --argstr from "$from" 2> "$work/said" > "$work/part" || { cat "$work/said" >&2; exit 1; }
  mv "$work/part" "$work/paths/$from"
done

# The lists of files. There is none for what the cache doesn't have, and that is no failure.
jq -r '.[][] | capture("^/nix/store/(?<hash>[^-]+)").hash' "$work"/paths/* | sort -u |
  while read -r hash; do
    [ -e "$work/lists/$hash" ] ||
      printf 'url = "https://cache.nixos.org/%s.ls"\noutput = "%s"\n' "$hash" "$work/lists/$hash"
  done > "$work/curl"
curl --silent --fail --compressed --parallel --parallel-max 100 --retry 3 --config "$work/curl" || true
[ "$(find "$work/lists" -type f | wc -l)" -gt 20000 ] || {
  echo "needs-system: cache.nixos.org has sent too few lists of files" >&2
  exit 1
}

cat > "$work/look" << 'END'
def at($path): reduce $path[] as $part (.root; .entries?[$part]?);
select(any(
  (["share","polkit-1","actions"], ["share","polkit-1","rules.d"], ["etc","polkit-1"],
   ["share","dbus-1","system-services"], ["share","dbus-1","system.d"], ["etc","dbus-1","system.d"]) as $path | at($path);
  (.entries? // {}) != {})) | input_filename | sub(".*/"; "")
END
# jq ends at a list that it can't read, such as one that came only in part. Then each one beside it gets a run of its own, and
# those without an answer are named. A few always are: they are packed in a way that curl may not know, and they belong to
# packages that are a single file or nothing.
export look="$work/look"
find "$work/lists" -type f -print0 | xargs -0 -n 200 -P 8 bash -c '
  found=$(jq -r -f "$look" "$@" 2> /dev/null) || found=$(for list; do
    jq -r -f "$look" "$list" 2> /dev/null || echo "needs-system: not read: $list" >&2
  done)
  [ -z "$found" ] || echo "$found"' _ > "$work/hits"

jq -r --rawfile hits "$work/hits" '
  ($hits | split("\n") | map({key: ., value: true}) | from_entries) as $hit
  | to_entries[] | select(any(.value[]; capture("^/nix/store/(?<hash>[^-]+)").hash as $hash | $hit[$hash])) | .key
' "$work"/paths/* | LC_ALL=C sort -u
