#!/usr/bin/env bash
# Starts Doma from memory, on a computer that runs another Linux. Put this, doma.iso and doma.iso.sha256 into one folder
# there, and run it in a terminal. It closes all programs.
#
#   bash try-doma.sh            Try Doma. Your disk stays as it is, and a restart brings your Linux back
#   bash try-doma.sh install    The same with the installer open
set -euo pipefail
cd "$(dirname "$0")"
for file in doma.iso doma.iso.sha256; do
  [ -e "$file" ] || { echo "Put $file beside this script first." >&2; exit 1; }
done
echo "Checking the image"
sha256sum --quiet --check doma.iso.sha256 || { echo "The image is damaged. Download it again." >&2; exit 1; }
place=$(mktemp -d)
sudo mount -o ro,loop doma.iso "$place"
sudo bash "$place/start-from-linux.sh" "$@" || { sudo umount "$place"; rmdir "$place"; exit 1; }
