# What the owner of the trial machine does, one start after the other. What comes out is in /tmp/shared/said.
set +e
# A file `start` in out begins with another one.
start=$(cat /var/start 2>/dev/null || cat /tmp/shared/start 2>/dev/null || echo 1)
echo $((start + 1)) > /var/start
mkdir -p /run/trial
chmod 777 /run/trial
keys=/var/lib/doma-keys
# The password of the account.
now=$(cat /var/now 2>/dev/null || echo amber)

say() { printf '\n== start %s: %s\n' "$start" "$*"; }
# is WHAT EXPECTED GOT
is() { if [ "$2" = "$3" ]; then echo "right: $1"; else echo "wrong: $1. It is \"$3\" and not \"$2\""; fi; }
as() { runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 "$@"; }
log() { journalctl -b -u doma-keys -o cat --no-pager -n "${1:-10}"; }
# How long until the session is there, or no.
sign_in() {
  rm -f /tmp/session /run/trial/answers
  printf %s "$1" > /run/trial/password
  since=$(date +%s.%N)
  systemctl reset-failed greetd 2>/dev/null
  systemctl restart greetd
  i=0
  until [ -e /tmp/session ] || [ $i -gt 110 ]; do sleep 0.1; i=$((i + 1)); done
  if [ -e /tmp/session ]; then
    gawk -v b="$since" '{printf "signed in after %.2f s\n", $1 - b}' /tmp/session
    signed=yes
  else
    signed=no
  fi
}
sign_out() {
  rm -f /run/trial/password
  systemctl restart greetd
  loginctl terminate-user amber 2>/dev/null
  until ! loginctl list-sessions --no-legend | grep -q ' amber '; do sleep 0.1; done
  # It waits for 3 seconds, in case the next session is on its way.
  sleep 4
}
state() { as ask status; }
# The service does something else than it should.
instead() {
  mkdir -p /run/systemd/system/doma-keys.service.d
  printf '[Service]\nType=simple\nExecStart=\nExecStart=%s\n' "$1" > /run/systemd/system/doma-keys.service.d/instead.conf
  systemctl daemon-reload
  systemctl restart doma-keys
}
as_before() {
  rm -rf /run/systemd/system/doma-keys.service.d
  systemctl daemon-reload
  systemctl reset-failed doma-keys
  systemctl restart doma-keys-sign-in.socket doma-keys-owner.socket doma-keys
}
# What `ssh-add` ends with: 2 without an agent, 1 if that has no key.
agent() { as SSH_AUTH_SOCK=/run/doma-keys/ssh ssh-add -l > /dev/null 2>&1; echo $?; }
# switch [NAME]: to another system, or back to the one that has started
switch() {
  "/run/booted-system${1:+/specialisation/$1}/bin/switch-to-configuration" test > /run/trial/switch 2>&1 || cat /run/trial/switch
}
new_password() { printf '%s\n' "$2" "$2" | passwd amber >/dev/null 2>&1; echo "passwd: $?"; }

first() {
  is "nothing is there before the first sign-in" "New no-apps" "$(state)"
  say "a wrong password"
  sign_in ember
  is "it signs nobody in" no "$signed"
  is "and Doma Keys has never heard of it" "New no-apps" "$(state)"
  is "nothing is on the disk" "" "$(ls -A $keys)"
  say "the right one"
  sign_in amber
  is "it signs in" yes "$signed"
  is "and opens Doma Keys" "Open apps" "$(as ask wait Open)"
  is "nobody else reads the folder" "700 doma-keys" "$(stat -c '%a %U' $keys)"
  log 5

  say "the service is replaced, killed, and there is another system"
  systemctl restart doma-keys
  is "it is open after a restart" "Open apps" "$(state)"
  systemctl kill -s KILL doma-keys
  sleep 1
  is "it is open after a crash" "Open apps" "$(state)"
  before=$(systemctl show -P MainPID doma-keys)
  /run/current-system/specialisation/newer/bin/switch-to-configuration test > /run/trial/switch 2>&1
  echo "the switch ended with $?"
  is "the switch has replaced it" yes "$([ "$before" != "$(systemctl show -P MainPID doma-keys)" ] && echo yes)"
  is "it is open after a switch" "Open apps" "$(state)"
  switch off
  is "turned off, SSH finds no agent" 2 "$(agent)"
  is "and it stays open" "Open apps" "$(state)"
  switch
  is "turned on again, it does, without a key in it" 1 "$(agent)"
  is "and it stays open" "Open apps" "$(state)"
  # Somebody signs out and in again within a second, while it is still open.
  rm -f /run/trial/password
  loginctl terminate-user amber
  sign_in amber
  sleep 8
  is "the end of the session before closes nothing" "Open apps" "$(state)"

  say "logind says that the screen is locked"
  # Its class is `user`. The systemd of the owner has a session, too, and that one has no screen.
  session=$(loginctl list-sessions --no-legend | gawk '$3 == "amber" && / user / {print $1}' | tail -1)
  path=$(busctl --json=short call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager GetSession s "$session" | sed 's/.*\["\(.*\)"\].*/\1/')
  busctl call org.freedesktop.login1 "$path" org.freedesktop.login1.Session SetLockedHint b true
  is "it locks" "Locked apps" "$(as ask wait Locked)"
  systemctl restart doma-keys
  is "it is locked after a restart, and apps go on" "Locked apps" "$(state)"
  is "no program tries a password" "Only the window of Doma Keys may do this." "$(as ask unlock amber)"
  is "it stays locked" "Locked apps" "$(state)"
  busctl call org.freedesktop.login1 "$path" org.freedesktop.login1.Session SetLockedHint b false

  say "what others can't"
  is "the owner doesn't read its files" no "$(as cat $keys/slots.json >/dev/null 2>&1 && echo yes || echo no)"
  is "the owner doesn't get to the socket of root" no "$(printf 'signed-in amber\nx' | as socat -t2 - UNIX-CONNECT:/run/doma-keys/sign-in 2>/dev/null | grep -q . && echo yes || echo no)"
  is "the owner doesn't end it" no "$(as kill "$(systemctl show -P MainPID doma-keys)" 2>/dev/null && echo yes || echo no)"
  is "the greeter doesn't get in" no "$(runuser -u greeter -- socat -t2 - UNIX-CONNECT:/run/doma-keys/owner < /dev/null 2>/dev/null && echo yes || echo no)"
  is "another account isn't taken for the owner" "not mine" "$(printf 'signed-in root\nx' | socat -t9 - UNIX-CONNECT:/run/doma-keys/sign-in)"
  head -c 3000 /dev/zero | socat -t9 - UNIX-CONNECT:/run/doma-keys/sign-in
  printf 'signed-in' | socat -t9 - UNIX-CONNECT:/run/doma-keys/sign-in
  head -c 3000 /dev/zero | as socat -t9 - UNIX-CONNECT:/run/doma-keys/owner > /dev/null
  is "nonsense ends nothing" "Locked apps" "$(state)"

  say "the sign-out"
  sign_out
  is "nothing stays open" "Locked no-apps" "$(state)"
  is "nothing is on the shelf" 0 "$(systemctl show -P NFileDescriptorStore doma-keys)"
  systemctl restart doma-keys
  is "also not after a restart" "Locked no-apps" "$(state)"

  say "a system with Kerberos"
  switch kerberos
  sign_in ember
  is "a wrong password signs nobody in" no "$signed"
  is "and Doma Keys never hears of it" "Locked no-apps" "$(state)"
  sign_in amber
  is "the right one does" yes "$signed"
  is "and opens it" "Open apps" "$(as ask wait Open)"
  sign_out
}

second() {
  say "after a restart of the computer"
  sign_in amber
  is "it opens" "Open apps" "$(as ask wait Open)"
  say "passwd by the owner"
  printf 'amber\nhorse\nhorse\n' | as /run/wrappers/bin/passwd 2>&1 | tail -1
  sleep 2
  log 3
  is "there are two ways in now" 2 "$(grep -c '"salt"' $keys/slots.json)"
  printf 'ember\nhorse2\nhorse2\n' | as /run/wrappers/bin/passwd 2>&1 | tail -1
  sleep 1
  is "a wrong old one changes nothing" 2 "$(grep -c '"salt"' $keys/slots.json)"
  say "the start before the disk had the new one"
  sign_out
  # As `keep-password.sh`, which the power has cut off.
  gawk -F: -v OFS=: '$1 == "amber" { $2 = old } { print }' old="$(cat /var/old-hash)" /etc/shadow > /etc/shadow.new
  cat /etc/shadow.new > /etc/shadow
}

third() {
  sign_in amber
  is "the old one signs in" yes "$signed"
  is "and opens it" "Open apps" "$(as ask wait Open)"
  is "now only that one does" 1 "$(grep -c '"salt"' $keys/slots.json)"
  say "sudo passwd, and the next sign-in"
  printf 'donkey\ndonkey\n' | as sudo passwd amber 2>&1 | tail -1
  sleep 2
  sign_out
  sign_in donkey
  is "it opens" "Open apps" "$(as ask wait Open)"
  say "changed while it is closed"
  sign_out
  new_password amber mule
  sleep 2
  is "it knows" "OtherPassword no-apps" "$(state)"
  sign_in mule
  is "the new one signs in" yes "$signed"
  sleep 2
  is "and Doma Keys waits for the old one" "OtherPassword no-apps" "$(state)"
  new_password amber donkey
  sign_out
  sign_in donkey
  is "it opens again with the old one" "Open apps" "$(as ask wait Open)"
  sign_out

  say "the service hangs"
  instead '/run/current-system/sw/bin/sleep infinity'
  sign_in donkey
  is "it signs in" yes "$signed"
  sign_out
  say "it can't start"
  instead /run/current-system/sw/bin/false
  sign_in donkey
  is "it signs in" yes "$signed"
  systemctl is-failed doma-keys doma-keys-sign-in.socket
  sign_out
  say "there is no socket"
  systemctl stop doma-keys-sign-in.socket doma-keys-owner.socket
  rm -f /run/doma-keys/sign-in /run/doma-keys/owner
  sign_in donkey
  is "it signs in" yes "$signed"
  sign_out
  as_before
  sign_in donkey
  is "it is as before" "Open apps" "$(as ask wait Open)"
  sign_out
  say "the program for PAM is missing"
  cp --remove-destination "$(readlink -f /etc/pam.d/login)" /etc/pam.d/login
  sed -i 's#[^ ]*/bin/doma-keys-sign-in#/nix/store/gone/bin/doma-keys-sign-in#' /etc/pam.d/login
  sign_in donkey
  is "it signs in" yes "$signed"
  sign_out
  echo donkey > /var/now
}

# breaks HOW, on both files if there is a second word
broken() {
  for file in slots.json ${2:-}; do
    case $1 in
      deleted) rm $keys/$file ;;
      empty) : > $keys/$file ;;
      cut) truncate -s 100 $keys/$file ;;
    esac
  done
  systemctl restart doma-keys
}

fourth() {
  sign_in $now
  is "it opens" "Open apps" "$(as ask wait Open)"
  sign_out
  for how in deleted empty cut; do
    say "slots.json is $how"
    broken $how
    sign_in $now
    is "it signs in" yes "$signed"
    is "and opens, with the one from the last sign-in" "Open apps" "$(as ask wait Open)"
    is "the file is whole again" yes "$(grep -q '"salt"' $keys/slots.json && echo yes)"
    sign_out
  done
  cp $keys/slots.json /run/trial/slots.json
  say "both are gone"
  broken deleted slots.last.json
  sums=$(cd $keys && find . -type f -exec sha256sum {} + | sort)
  sign_in $now
  is "it signs in" yes "$signed"
  sleep 2
  is "and says that nobody can open it" "Damaged no-apps" "$(state)"
  is "nothing was made anew" "$sums" "$(cd $keys && find . -type f -exec sha256sum {} + | sort)"
  sign_out
  install -o doma-keys -g doma-keys -m 600 /run/trial/slots.json $keys/slots.json
  systemctl restart doma-keys
  sign_in $now
  is "with the file it opens again" "Open apps" "$(as ask wait Open)"

  say "at rest"
  process=$(systemctl show -P MainPID doma-keys)
  switches() { gawk '/ctxt/ {s += $2} END {print s}' /proc/"$process"/task/*/status; }
  # Until the stand-in for the greeter has gone. The end of its session is news from logind.
  sleep 15
  before=$(switches)
  sleep 20
  is "it doesn't wake up in 20 seconds" 0 $(($(switches) - before))
  systemctl show doma-keys -p MemoryPeak -p MemoryCurrent
  systemd-analyze security doma-keys.service --no-pager | tail -1
  sign_out
}

fifth() {
  since5=$(date +%s)
  say "a full disk, with nothing on it yet"
  systemctl stop doma-keys doma-keys-sign-in.socket doma-keys-owner.socket
  mkfs.ext4 -q /dev/vdb
  mv $keys $keys-before
  mkdir -m 700 $keys
  mount /dev/vdb $keys
  rmdir $keys/lost+found
  chown doma-keys: $keys
  chmod 700 $keys
  runuser -u doma-keys -- mkdir $keys/before-1
  runuser -u doma-keys -- dd if=/dev/zero of=$keys/before-1/full bs=4k 2>/dev/null
  as_before
  sign_in $now
  is "it signs in" yes "$signed"
  sleep 2
  is "and nothing is open that a restart would lose" "New no-apps (The disk is full, so nothing new can be saved.)" "$(state)"
  sign_out
  rm $keys/before-1/full
  sign_in $now
  is "with room, it is made" "Open apps" "$(as ask wait Open)"
  sign_out
  say "a full disk, with everything on it"
  runuser -u doma-keys -- dd if=/dev/zero of=$keys/before-1/full bs=4k 2>/dev/null
  sign_in $now
  is "it signs in" yes "$signed"
  as ask wait Open | grep -q '^Open apps' && echo "right: and it opens" || echo "wrong: it is $(state)"
  printf '%s\nzebra\nzebra\n' $now | as /run/wrappers/bin/passwd 2>&1 | tail -1
  sleep 2
  state
  rm $keys/before-1/full
  sign_out
  sign_in zebra
  is "the new password signs in" yes "$signed"
  sleep 2
  state
  journalctl -b -u doma-keys -o short-precise --no-pager --since "@$since5"
  ls -la $keys
}

[ -e /var/old-hash ] || gawk -F: '$1 == "amber" { print $2 }' /etc/shadow > /var/old-hash
last=5
case $start in 1) first ;; 2) second ;; 3) third ;; 4) fourth ;; 5) fifth ;; esac
journalctl -b -o cat --no-pager -u doma-keys -p warning | sort | uniq -c | tail -20
sync
if [ "$start" -lt $last ]; then
  systemctl reboot
else
  echo "the end"
  systemctl poweroff
fi
