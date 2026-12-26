#!/usr/bin/env bash
# states.sh [FOLDER]: takes the picture of the design's controls in all their states, which `tests/states.rs` compares the
# toolkit with. Needs Firefox and Node. With a folder, it leaves the page there and writes the picture into it.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
design=$here/../../../../design
to=${1:-$(mktemp -d)}
mkdir -p "$to/profile"
cp -r "$design"/fonts "$design"/fonts.conf "$design"/*.js "$to"
# A picture can't point at or press everything at once, so that becomes a class.
sed 's/:hover/.hover/g; s/:active/.active/g' "$design/style.css" > "$to/style.css"
{ sed '/<div id="screen">/,$d' "$design/index.html"; cat "$here/states.html"; } > "$to/states.html"
FONTCONFIG_FILE=$to/fonts.conf timeout 60 firefox --headless --no-remote --profile "$to/profile" --window-size 720,760 \
  --screenshot "$to/states.png" "file://$to/states.html" > /dev/null 2>&1
if [ $# = 0 ]; then cp "$to/states.png" "$here/states.png"; rm -rf "$to"; fi
