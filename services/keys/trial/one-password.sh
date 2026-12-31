# What happens in the machine of `one-password.nix`. What comes out is in /tmp/shared/said.
set +e
mkdir -p /run/trial
unit=doma-keys-1password
socket=/run/doma-keys/1password

say() { printf '\n== %s\n' "$*"; }
# is WHAT EXPECTED GOT
is() { if [ "$2" = "$3" ]; then echo "right: $1"; else echo "wrong: $1. It is \"$3\" and not \"$2\""; fi; }
as() { runuser -u amber -- timeout 20 "$@"; }
running() { systemctl is-active $unit; }
main() { systemctl show -P MainPID $unit; }
# In place of the service: connects, signs somebody in who doesn't exist, and stays there for so many seconds.
connects() { runuser -u doma-keys -- try_op line $socket "$1"; }
comes() { i=0; until grep -q "$1" /run/trial/line 2>/dev/null || [ $i -gt 300 ]; do sleep 0.1; i=$((i + 1)); done; }
ends() { i=0; while [ "$(running)" != inactive ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i + 1)); done; echo $i; }

say "Doma Keys opens, and nothing of 1Password runs"
printf %s amber > /run/trial/password
systemctl restart greetd
i=0
until [ -e /tmp/session ] || [ $i -gt 110 ]; do sleep 0.1; i=$((i + 1)); done
as ask wait Open
is "nothing runs that nobody has asked for" inactive "$(running)"
is "the socket waits" active "$(systemctl is-active $unit.socket)"

say "Who gets there"
as socat -u /dev/null UNIX-CONNECT:$socket 2>&1 | grep -o 'Permission denied' | head -1 > /run/trial/denied
is "a program of the owner" "Permission denied" "$(cat /run/trial/denied)"
is "still nothing runs" inactive "$(running)"

say "With op, in its real unit"
mkdir -p /var/lib/$unit
cp -r /tmp/shared/op/op /var/lib/$unit/op
chown -R $unit:$unit /var/lib/$unit
connects 45 > /run/trial/line 2>&1 &
comes said
cat /run/trial/line
journalctl -b --no-pager -o cat -u $unit | tail -5
is "op runs, and nobody has to fetch it" 0 "$(grep -c fetches /run/trial/line)"
is "it says that there is no network" 1 "$(grep -c 'said: Err(NoNetwork)' /run/trial/line)"
is "it has made its folder" yes "$([ -e /run/$unit/run ] && echo yes)"
ls -la /run/$unit /run/$unit/run /run/$unit/tmp 2>&1 | head -30
process=$(main)
for file in "/proc/$process/environ" "/run/$unit" "/var/lib/$unit"; do
  as ls "$file" > /dev/null 2>&1 && as head -c 1 "$file" > /dev/null 2>&1 && echo "wrong: the owner can read $file"
done
is "nobody can look into it" 1 "$(as cat "/proc/$process/environ" 2>&1 | grep -c 'Permission denied\|No such')"
sleep 2
switches() { cat /proc/"$process"/task/*/status | gawk '/ctxt/ {s += $2} END {print s}'; }
before=$(switches)
sleep 20
is "it doesn't wake up in 20 seconds" 0 $(($(switches) - before))
systemctl show -P MemoryCurrent $unit
wait
echo "$(ends) tenths of a second after the end of the connection"
is "it ends with the connection" inactive "$(running)"
is "and so does its folder" no "$([ -e /run/$unit ] && echo yes || echo no)"
is "and whatever op has left" 0 "$(ps -u $unit 2>/dev/null | grep -vc PID)"

say "Again and again"
for _ in $(seq 40); do runuser -u doma-keys -- socat -u /dev/null UNIX-CONNECT:$socket; done
ends > /dev/null
is "the socket still waits" active "$(systemctl is-active $unit.socket)"
rm -f /run/trial/line
connects 5 > /run/trial/line 2>&1 &
comes said
is "it still comes" 1 "$(grep -c 'said: Err(NoNetwork)' /run/trial/line)"

say "A crash"
# Not SEGV, because Rust looks at that one itself and goes on if it came from somebody else.
[ "$(main)" -gt 1 ] && kill -ABRT "$(main)"
wait
ends > /dev/null
journalctl -b --no-pager > /run/trial/journal
is "it has crashed" 1 "$(grep -c 'status=6/ABRT' /run/trial/journal)"
is "nobody hears a secret" 0 "$(grep -c 'A3-HUNTER\|hunter2' /run/trial/journal)"
journalctl -b --no-pager -u $unit | tail -15
rm -f /run/trial/line
connects 1 > /run/trial/line 2>&1
is "the next one is fine" 1 "$(grep -c 'said: Err(NoNetwork)' /run/trial/line)"
systemd-analyze security $unit --no-pager | tail -1
is "it was a sign-in as any other" "Open" "$(as ask status | cut -d' ' -f1)"
sync
echo "the end"
systemctl poweroff
