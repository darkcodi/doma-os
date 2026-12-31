# portal.sh WHAT...: the same with Doma's portal beside it (BOX/doma-portal, and the two files of services/portal/data in BOX/portals). It has no
# keys for programs outside of rooms, and these have to go on with the Secret Service.
export XDG_DESKTOP_PORTAL_DIR=/box/portals
/box/doma-portal > "/box/$NAME.portal" 2>&1 &
until busctl --user status org.freedesktop.impl.portal.desktop.doma > /dev/null 2>&1; do sleep 0.05; done
/box/xdg-desktop-portal/libexec/xdg-desktop-portal > /dev/null 2>&1 &
until busctl --user status org.freedesktop.portal.Desktop > /dev/null 2>&1; do sleep 0.05; done
busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop | grep -o "org.freedesktop.portal.Secret "
what=$1
shift
bash "/try/$what" "$@"
