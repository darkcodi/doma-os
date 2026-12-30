export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
OO7=/nix/store/l4p8wmxadrck6il06xmmm4jvpc3b54az-oo7-server-0.7.1
$(ls -d /try/app-dbus/bin/dbus-daemon) --config-file=/try/session.conf --address=$DBUS_SESSION_BUS_ADDRESS --nofork --nopidfile 2>/dev/null &
until [ -S /run/user/1000/bus ]; do :; done
if [ "$SERVER" = oo7 ]; then
  echo -n amber | $OO7/libexec/oo7-daemon --login > /out/$NAME.server 2>&1 &
fi
[ -n "$SERVER_CMD" ] && $SERVER_CMD > /out/$NAME.server 2>&1 &
busctl --user --timeout=20 --quiet monitor >/dev/null 2>&1 & kill $! 2>/dev/null
/try/app-dbus/bin/dbus-monitor --session "destination=org.freedesktop.secrets" "sender=org.freedesktop.secrets" > /out/$NAME.calls 2>&1 &
until busctl --user status org.freedesktop.secrets >/dev/null 2>&1; do read -t 0.05 < <(:); i=$((i+1)); [ $i -gt 400 ] && { echo no server; break; }; done
/try/app-xorg.xvfb/bin/Xvfb :7 -screen 0 1200x800x24 >/dev/null 2>&1 &
export DISPLAY=:7
"$@"
code=$?
kill $(jobs -p) 2>/dev/null
exit $code
