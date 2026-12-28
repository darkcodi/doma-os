# How large the dialog has to be, so that the sign-in comes in the same size: what the compositor works out for this display
# (`scale` in compositor/src/backend/drm/layout.rs), in hundredths. doma.script can't ask the display. It can only see whether
# there is a picture, so the answer is a link to one, such as /run/doma-splash/125.png. udev runs this for each display.
#
# size.sh [DRM OUT LIDS]
export LC_ALL=C
if [ -z "${1:-}" ]; then export PATH=/bin; fi
drm=${1:-/sys/class/drm} out=${2:-/run/doma-splash} lids=${3:-/proc/acpi/button/lid}
# A closed panel may still be offered by the firmware. Tell Plymouth its native mode, when known.
rm -f "$out"/closed-*.png
for lid in "$lids"/*/state; do
  [ -r "$lid" ] && read -r _ state < "$lid" && [ "$state" = closed ] || continue
  for panel in "$drm"/card*-{eDP,LVDS,DSI}-*/modes; do
    [ -r "$panel" ] && read -r mode < "$panel" && [[ $mode =~ ^[0-9]+x[0-9]+$ ]] || continue
    mkdir -p "$out"
    ln -sf /etc/plymouth/doma/100/keyboard.png "$out/closed-$mode.png"
  done
done
# The owner has chosen one (nix/modules/splash.nix).
if [ -z "${1:-}" ] && read -r found 2> /dev/null < /etc/plymouth/doma/scale; then
  mkdir -p /run/doma-splash
  ln -sf "/etc/plymouth/doma/$found/keyboard.png" "/run/doma-splash/$found.png"
  exit 0
fi
# udev hears of a card a moment before the kernel has made its connectors.
case ${DEVPATH##*/} in
  *-*) ;;
  card*) for _ in {1..50}; do compgen -G "/sys$DEVPATH/card*-*" > /dev/null && break; sleep 0.02; done ;;
esac
found=
for connector in "$drm"/card*-*; do
  # Until somebody asks, the kernel doesn't know what is connected.
  [ -s "$connector/edid" ] || echo detect 2> /dev/null > "$connector/status"
  # That of a virtual machine answers a moment later.
  case $connector in
    *-Virtual-*) for _ in {1..25}; do [ -s "$connector/edid" ] && break; sleep 0.02; done ;;
  esac
  [ "$(cat "$connector/status" 2> /dev/null)" = connected ] || continue
  # What a display says about itself: its size in centimeters, and first of all the picture that suits it.
  e=($(od -An -v -tu1 -N128 "$connector/edid"))
  [ ${#e[@]} = 128 ] || continue
  across=$((e[21] * 10)) down=$((e[22] * 10))
  width=$((e[56] + (e[58] >> 4 << 8))) height=$((e[59] + (e[61] >> 4 << 8)))
  # Laptops are nearer to the eyes than displays on a desk.
  case $connector in *-eDP-* | *-LVDS-* | *-DSI-*) built_in=1 ordinary=135 ;; *) built_in= ordinary=110 ;; esac
  quarters=4
  if [ $across -ge 100 ] && [ $down -ge 60 ] && [ $across,$down != 160,90 ] && [ $across,$down != 160,100 ]; then
    most=$((width * 4 / 960 < height * 4 / 540 ? width * 4 / 960 : height * 4 / 540))
    # The number of quarters that is nearest to `dots for each inch / ordinary`, without square roots.
    while [ $quarters -lt $most ] && [ $quarters -lt 12 ] &&
      [ $(((2 * quarters + 1) ** 2 * (across ** 2 + down ** 2) * ordinary ** 2 * 100)) -le $(((width ** 2 + height ** 2) * 64516 * 64)) ]; do
      quarters=$((quarters + 1))
    done
  fi
  [ -n "$found" ] && [ -z "$built_in" ] || found=$((quarters * 25))
  [ -z "$built_in" ] || break
done
[ -n "$found" ] || exit 0
mkdir -p "$out"
rm -f "$out"/[0-9]*.png
ln -s "/etc/plymouth/doma/$found/keyboard.png" "$out/$found.png"
