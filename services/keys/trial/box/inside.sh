# The first program in the box: brings the bus, the Secret Service and a display, and then does what somebody wants.
export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus
/box/dbus/bin/dbus-daemon --config-file=/try/session.conf --nofork --nopidfile 2> /dev/null &
until [ -S /run/user/1000/bus ]; do sleep 0.05; done
/box/apps > "/box/$NAME.keys" 2>&1 &
/box/dbus/bin/dbus-monitor --session "destination=org.freedesktop.secrets" "sender=org.freedesktop.secrets" > "/box/$NAME.calls" 2>&1 &
until busctl --user status org.freedesktop.secrets > /dev/null 2>&1; do sleep 0.05; done
/box/xvfb/bin/Xvfb :7 -screen 0 1200x800x24 > /dev/null 2>&1 &
what=$1
shift
bash "/try/$what" "$@"
code=$?
kill $(jobs -p) 2> /dev/null
exit $code
