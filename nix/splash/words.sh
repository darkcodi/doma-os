# The two lines at the bottom, which are different on every computer. Its name, and the keyboard that types the passphrase.
# words.sh FONTS OUT NAME KEYBOARD
fonts=$1 out=$2 name=$3 keyboard=$4
line() {
  printf '<svg xmlns="http://www.w3.org/2000/svg" width="400" height="24" viewBox="0 0 400 24"><defs><filter id="s" x="-20%%" y="-100%%" width="140%%" height="300%%"><feDropShadow dx="0" dy="1" stdDeviation="0" flood-color="#000" flood-opacity=".45"/></filter></defs><text x="%s" y="17" font-family="IBM Plex Sans" font-size="13" fill="#fff" fill-opacity=".85" text-anchor="%s" filter="url(#s)">%s</text></svg>' "$1" "$2" "$3"
}
for size in 1:1 15:1.5 2:2 3:3; do
  mkdir -p "$out/${size%:*}"
  draw() { resvg --skip-system-fonts --use-fonts-dir "$fonts" --zoom "${size#*:}" - "$out/${size%:*}/$1.png"; }
  line 2 start "Keyboard: $keyboard" | draw keyboard
  line 398 end "$name" | draw computer
done
