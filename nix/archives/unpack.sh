# Sourced by a builder in the Nix sandbox. Nothing from the archive is run or extracted by name.
set -euo pipefail
check() {
  [ "$(stat -c %s "$1")" = "$2" ] || { echo "$4 size mismatch" >&2; exit 1; }
  printf '%s  %s\n' "$3" "$1" | sha256sum --status -c - ||
    { echo "$4 SHA-256 mismatch" >&2; exit 1; }
}
check "$archive" "$fileSize" "$sha256" archive
mkdir -p "$out/bin"
member="bin/$program"
file="$out/$member"
# Bound the decoder's working memory and the entire tar stream, including any extra members.
limit=$((unpackedSize + 65536))
zstd --quiet --decompress --memory=128MB --stdout "$archive" | head -c "$((limit + 1))" > members.tar
[ "$(stat -c %s members.tar)" -le "$limit" ]
[ "$(tar --ignore-zeros --quoting-style=escape -tf members.tar)" = "$member" ]
[[ "$(tar --ignore-zeros -tvf members.tar)" == -* ]]
tar -xOf members.tar -- "$member" | head -c "$((unpackedSize + 1))" > "$file"
check "$file" "$unpackedSize" "$binarySha256" binary
if [ "${complete:-}" = 1 ]; then
  # The full set also has firmware. Its caller checks and installs each file by kind.
  exit 0
fi
# readelf inspects the file without invoking its interpreter. Keep the architecture, loader,
# linked libraries and their search paths exactly as in the checked release.
runtime() {
  readelf -Whld "$1" | grep -E 'Class:|Data:|Machine:|Requesting program interpreter|NEEDED|RUNPATH|RPATH'
}
expected=$(runtime "$base/$member")
actual=$(runtime "$file")
[ "$actual" = "$expected" ] || { echo "$program needs a different runtime" >&2; exit 1; }
chmod 0555 "$file"
