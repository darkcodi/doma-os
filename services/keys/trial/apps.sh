# What the owner of the machine in `apps.nix` does with apps and their passwords. What comes out is in /tmp/shared/said.
set +e
mkdir -p /run/trial
chmod 777 /run/trial
mkfifo -m 666 /run/trial/open /run/trial/said
keys=/var/lib/doma-keys
rings=/home/amber/.local/share/keyrings/v1
after=/run/current-system
before=$after/specialisation/before
newer=$after/specialisation/newer
# They stay the same when the system is switched.
after=$(readlink -f $after)
before=$(readlink -f "$before")
newer=$(readlink -f "$newer")

say() { printf '\n== %s\n' "$*"; }
# is WHAT EXPECTED GOT
is() { if [ "$2" = "$3" ]; then echo "right: $1"; else echo "wrong: $1. It is \"$3\" and not \"$2\""; fi; }
as() { runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 timeout 60 "$@"; }
# A real part of Doma, which the session manager starts.
part() { echo "$*" > /run/trial/open; timeout 60 cat /run/trial/said; }
sign_in() {
  rm -f /tmp/session /run/trial/answers
  printf %s "$1" > /run/trial/password
  systemctl restart greetd
  i=0
  until [ -e /tmp/session ] || [ $i -gt 110 ]; do sleep 0.1; i=$((i + 1)); done
  [ -e /tmp/session ] || echo "wrong: $1 doesn't sign in"
}
sign_out() {
  rm -f /run/trial/password
  systemctl restart greetd
  loginctl terminate-user amber 2>/dev/null
  until ! loginctl list-sessions --no-legend | grep -q ' amber '; do sleep 0.1; done
  # Its message bus goes a moment later.
  until ! systemctl is-active -q user@1000; do sleep 0.1; done
}
switch() {
  "$1/bin/switch-to-configuration" test > /run/trial/switch 2>&1
  echo "the switch ended with $?"
}
oo7() { as systemctl --user is-active oo7-daemon; }
kept() { ls $keys/old 2>/dev/null | grep -vc list; }

say "Doma as it was, with oo7"
switch "$before"
sign_in amber
until [ "$(oo7)" = active ]; do sleep 0.2; done
is "Chromium saves its key" saved "$(as chromium save chromium one)"
is "Mail saves its token" saved "$(as doma-mail save doma-mail token-1)"
is "a script saves something" saved "$(as stranger save backup night)"

say "the update arrives in the middle of the session"
switch "$after"
is "oo7 goes on" active "$(oo7)"
is "Chromium finds its key" one "$(as chromium read chromium)"
is "nothing is in Doma Keys yet" 0 "$(kept)"
say "a new password, and another update, in the same session"
printf 'amber\nhorse\nhorse\n' | as /run/wrappers/bin/passwd 2>&1 | tail -1
sleep 1
switch "$newer"
is "oo7 goes on" active "$(oo7)"
is "Chromium finds its key" one "$(as chromium read chromium)"
switch "$after"
say "the screen is unlocked in that session, so Doma Keys opens and takes over what is there"
printf horse | PAM_TYPE=auth PAM_USER=amber "$after/sw/bin/doma-keys-sign-in"
until [ "$(kept)" = 1 ]; do sleep 0.2; done
is "oo7 still answers" oo7-daemon "$(as busctl --user status org.freedesktop.secrets | sed -n 's/^Comm=//p')"
is "Chromium finds its key" one "$(as chromium read chromium)"
is "Mail saves another token, which only oo7 has" saved "$(as doma-mail save doma-mail token-2)"

say "the next sign-in"
sign_out
sign_in horse
is "Chromium finds its key at once, and nobody is asked" one "$(as chromium read chromium)"
is "oo7 doesn't run" inactive "$(oo7)"
is "Mail finds the newest token, also if Doma Keys had an older one" token-2 "$(part doma-mail read doma-mail)"
is "a program that only calls itself Mail gets nothing" "" "$(as doma-mail read doma-mail | grep token)"
is "another program gets nothing" "" "$(as stranger read chromium | grep one)"
is "the file of oo7 is here" 1 "$(kept)"
is "and still at home" 1 "$(ls $rings | grep -c keyring)"
is "nothing in there can be read" "" "$(grep -rla 'token-\|chromium\|GnomeKeyring' $keys)"
is "Signal is new" saved "$(as chromium save signal key)"
journalctl -b -u doma-keys -o cat --no-pager | grep -i "oo7\|secrets" | tail -5
is "Doma Keys has no problem" "Open apps" "$(as ask status)"
is "no password is in the log" "" "$(journalctl -b -o cat --no-pager | grep 'token-[12]\|^one$')"

say "two updates in one session"
for system in "$newer" "$after"; do
  switch "$system"
  is "Chromium finds its key" one "$(as chromium read chromium)"
  is "Mail finds its token" token-2 "$(part doma-mail read doma-mail)"
done
systemctl kill -s KILL doma-keys
is "and right after a crash" one "$(as chromium read chromium)"

say "an app that is faster than the desktop"
desk=$(pidof doma-keys-desk)
kill -STOP $desk
systemctl restart doma-keys
as chromium read chromium > /run/trial/early &
reading=$!
sleep 3
is "it waits" "" "$(cat /run/trial/early)"
kill -CONT $desk
wait $reading
is "and finds its key" one "$(cat /run/trial/early)"
kill -STOP $desk
systemctl restart doma-keys
since=$(date +%s)
is "if the desk never comes, it hears an error" "" "$(as chromium read chromium | grep -x 'one\|nothing')"
is "and that after half a minute" yes "$([ $(($(date +%s) - since)) -lt 45 ] && echo yes)"
kill -CONT $desk
until [ "$(as busctl --user status org.freedesktop.secrets 2>/dev/null | sed -n 's/^Comm=//p')" ]; do sleep 0.5; done

say "a visit in the older Doma"
sign_out
switch "$before"
sign_in horse
until [ "$(oo7)" = active ]; do sleep 0.2; done
is "Chromium finds its key" one "$(as chromium read chromium)"
is "Mail gets a new token" saved "$(as doma-mail save doma-mail token-3)"
is "Signal makes a new key, because its own isn't there" saved "$(as chromium save signal other)"
sign_out
switch "$after"
sign_in horse
is "back here, Mail goes on with the new token" token-3 "$(part doma-mail read doma-mail)"
is "Signal still has the key from here" key "$(as chromium read signal)"
is "Chromium, too" one "$(as chromium read chromium)"
is "only the newest file is kept" 1 "$(kept)"

say "a sign-in with nothing of oo7"
sign_out
rm -r $rings
sign_in horse
is "Chromium finds its key" one "$(as chromium read chromium)"
is "Mail, too" token-3 "$(part doma-mail read doma-mail)"

say "a program that wants to end Doma Keys"
pid=$(systemctl show -P MainPID doma-keys)
as stranger nonsense
is "it goes on after a message that nobody has sealed" "$pid" "$(systemctl show -P MainPID doma-keys)"
as mkdir -p $rings
for i in 1 2 3 4 5 6 7 8 9 10; do as truncate -s 64M "$rings/large-$i.keyring"; done
for i in 1 2 3 4 5 6 7; do as truncate -s 4M "$rings/a-$i.keyring"; done
# The number of rounds is the largest one. oo7 takes 100,000.
as sh -c "{ printf 'GnomeKeyring\n\r\000\n\001\000\040\000\000\000'; head -c 32 /dev/zero; printf '\377\377\377\377'; head -c 64 /dev/zero; } > $rings/0.keyring"
systemctl restart doma-keys
is "and with files that no memory has room for" one "$(as chromium read chromium)"
sign_out
sign_in horse
is "after a sign-in, too, though one file would take an hour" one "$(as chromium read chromium)"
is "it has never been ended for that" 0 "$(journalctl -b -u doma-keys -o cat --no-pager | grep -ciE 'oom|dumped')"
echo "the most memory: $(($(systemctl show -P MemoryPeak doma-keys) >> 20)) MB"

say "it ends again and again"
for i in $(seq 22); do
  until systemctl is-active -q doma-keys || systemctl is-failed -q doma-keys; do sleep 0.1; done
  pid=$(systemctl show -P MainPID doma-keys)
  systemctl kill -s KILL doma-keys 2>/dev/null
  while [ "$pid" != 0 ] && [ "$(systemctl show -P MainPID doma-keys)" = "$pid" ]; do sleep 0.1; done
done
is "it is there again, and still open" one "$(as chromium read chromium)"
is "its window finds it, too" "Open apps" "$(as ask status)"
sign_out
echo "the end"
systemctl poweroff
