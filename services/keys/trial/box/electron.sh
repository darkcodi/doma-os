# VSCodium and Signal, twice, with the word that Doma gives them (crates/who/src/electron.rs).
word=--password-store=gnome-libsecret
all="$word --no-sandbox --disable-gpu --ozone-platform=x11"
for start in 1 2; do
  timeout 14 /box/vscodium/bin/codium $all --verbose --user-data-dir /home/amber/codium > "/box/$NAME.codium$start" 2>&1
  echo "VSCodium: $(grep -o 'Encryption is available.*' "/box/$NAME.codium$start" | head -1)"
  timeout 14 /box/signal-desktop/bin/signal-desktop $all > "/box/$NAME.signal$start" 2>&1
  echo "Signal: $(grep -o '"[a-zA-Z]*[kK]ey": "......\|"safeStorageBackend.*' /home/amber/.config/Signal/config.json | tr '\n' ' ')"
done
