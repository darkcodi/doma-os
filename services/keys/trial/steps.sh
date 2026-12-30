# What the owner of the trial machine does, one start after the other. What comes out is in /tmp/shared/said.
set +e
start=$(cat /var/start 2>/dev/null || echo 1); echo $((start + 1)) > /var/start
say() { printf '\n== start %s: %s\n' "$start" "$*"; }
log() { journalctl -b -u doma-keys -o cat --no-pager --since "@$since" | sed 's/\x1b\[[0-9;]*m//g' | grep -v '^\(Start\|Stopp\|Deactiv\|Consumed\)' | tail -${1:-30}; }
as() { runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus "$@"; }
mkdir -p /run/trial; chmod 777 /run/trial
# sign_in PASSWORD: how long until the session is there, or what greetd says
sign_in() {
  rm -f /tmp/session /run/trial/answers; printf %s "$1" > /run/trial/password; since=$(date +%s.%N)
  systemctl restart greetd
  i=0; until [ -e /tmp/session ] || [ $i -gt 110 ]; do sleep 0.1; i=$((i + 1)); done
  if [ -e /tmp/session ]; then
    gawk -v b="$since" '{printf "signed in after %.2f s\n", $1 - b}' /tmp/session
  else echo "not signed in"; fi
  echo "greetd said: $(cat /run/trial/answers 2>/dev/null)"
}
sign_out() { rm -f /run/trial/password; systemctl restart greetd; loginctl terminate-user amber 2>/dev/null; sleep 2; }
state() { printf 'state\n' | as socat -t9 - UNIX-CONNECT:/run/doma-keys/owner; }
. /tmp/shared/start-$start.sh
sync
if [ -e /tmp/shared/start-$((start + 1)).sh ]; then systemctl reboot; else systemctl poweroff; fi
