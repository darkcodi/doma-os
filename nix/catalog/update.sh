#!/usr/bin/env bash
# Writes sources.json for the nixpkgs in flake.lock. To be run whenever that has moved.
# Needs curl, jq and nix. An argument names another commit of nixos-appstream-data, or `main` for the newest one.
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
