#!/usr/bin/env bash
# Writes sources.json for the nixpkgs in flake.lock, and the list of apps that need a part of the system
# (crates/profile/src/needs-system.txt). To be run whenever flake.lock has moved. The list takes about 7 minutes.
# Needs brotli, curl, jq, openssl and nix. An argument names another commit of nixos-appstream-data, or `main` for the newest one.
set -euo pipefail
cd "$(dirname "$0")"

locked=$(jq '.nodes[.nodes[.root].inputs.nixpkgs]' ../../flake.lock)
revision=$(jq -r .locked.rev <<<"$locked")
time=$(jq -r .locked.lastModified <<<"$locked")
channel=$(jq -r .original.ref <<<"$locked")

# nixos-26.11 is in nixos/26.11/, and a version of it in nixos/26.11/nixos-26.11.3468.a70507a5bf7d/.
prefix="${channel%%-*}/${channel#*-}/"
marker=
while :; do
  list=$(curl -fsS "https://nix-releases.s3.amazonaws.com/?prefix=$prefix&delimiter=/&marker=$marker")
  keys=$(grep -o '<Key>[^<]*' <<<"$list" | cut -c6-)
  key=$(grep "\.${revision:0:12}\$" <<<"$keys" || true)
  [ -z "$key" ] || break
  grep -q '<IsTruncated>true' <<<"$list" || {
    echo "NixOS hasn't published $revision in the channel $channel." >&2
    exit 1
  }
  marker=$(tail -n1 <<<"$keys")
done
url="https://releases.nixos.org/$key/packages.json.br"

list=$(mktemp)
trap 'rm -f "$list"' EXIT
curl -fsS -o "$list" "$url"
hash="sha256-$(openssl dgst -sha256 -binary "$list" | base64)"

nix="nix --extra-experimental-features nix-command --extra-experimental-features flakes"
appstream=$(jq .appstream sources.json)
if [ $# -gt 0 ]; then
  fetched=$($nix flake prefetch --json "github:snowfallorg/nixos-appstream-data/$1")
  appstream=$(jq '{owner: .locked.owner, repo: .locked.repo, rev: .locked.rev, hash: .hash}' <<<"$fetched")
fi

jq -n --arg revision "$revision" --argjson time "$time" --arg url "$url" --arg hash "$hash" --argjson appstream "$appstream" '{
  comment: "Made by update.sh. The package list belongs to the nixpkgs in flake.lock.",
  nixpkgs: { revision: $revision, time: $time, packages: { url: $url, hash: $hash } },
  appstream: $appstream
}' >sources.json.new
mv sources.json.new sources.json

nixpkgs=$($nix flake prefetch --json "$(jq -r '.locked | "github:\(.owner)/\(.repo)/\(.rev)"' <<<"$locked")" | jq -r .storePath)
apps=../../crates/profile/src/needs-system.txt
cat >"$apps.new" <<END
# Apps that need a part of the system, by their names in nixpkgs. All others are links in the set of apps, and there at once.
#
# In these packages are files that only count from the system's own folder, /run/current-system/sw: actions and rules for
# polkit, services and policies for the system bus. A few need settings of the system instead.
#
# Made by nix/catalog/update.sh for nixpkgs ${revision:0:12}. What it doesn't find is in nix/catalog/needs-system-by-hand.txt.
END
{
  ./needs-system.sh "$nixpkgs" "$list"
  grep -v -e '^#' -e '^$' needs-system-by-hand.txt
} | LC_ALL=C sort -u >>"$apps.new"
mv "$apps.new" "$apps"
