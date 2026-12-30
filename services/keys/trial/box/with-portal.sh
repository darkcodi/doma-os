export XDG_DESKTOP_PORTAL_DIR=/try/portals
/nix/store/an37wwghhaa7xz0krlxlsg26cbn6ddgm-oo7-portal-0.7.1/libexec/oo7-portal -v > /out/$NAME.portal 2>&1 &
until busctl --user status org.freedesktop.impl.portal.desktop.oo7 >/dev/null 2>&1; do read -t 0.05 < <(:); done
/nix/store/ad6vsvyri7n5iw0jyvvi6lp433ijm602-xdg-desktop-portal-1.22.1/libexec/xdg-desktop-portal -v > /out/$NAME.xdp 2>&1 &
until busctl --user status org.freedesktop.portal.Desktop >/dev/null 2>&1; do read -t 0.05 < <(:); done
"$@"
