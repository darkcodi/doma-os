# The setup of this computer has left the entries of another one, as root and before Doma Keys has ever run (`crates/vault/src/arrive.rs`).
# With the real units: does the service get the folder, and does the first sign-in take them in? Instead of steps.sh:
#
#   cargo run -p doma-vault --example arrive -- WORK/out/arrive amber
#   cp services/keys/trial/arrive.sh WORK/out/steps
#   services/keys/trial/try.sh PROGRAMS WORK
set +e
mkdir -p /run/trial
chmod 777 /run/trial
keys=/var/lib/doma-keys
is() { if [ "$2" = "$3" ]; then echo "right: $1"; else echo "wrong: $1. It is \"$3\" and not \"$2\""; fi; }
as() { runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 "$@"; }
sign_in() {
  rm -f /tmp/session /run/trial/answers
  printf %s "$1" > /run/trial/password
  systemctl reset-failed greetd 2>/dev/null
  systemctl restart greetd
  i=0
  until [ -e /tmp/session ] || [ $i -gt 110 ]; do sleep 0.1; i=$((i + 1)); done
}

# As the installer leaves it on the new disk.
systemctl stop doma-keys
rm -rf $keys
mkdir -m 700 $keys
install -m 600 /tmp/shared/arrive $keys/arrive
is "it belongs to root" "700 root 600 root" "$(stat -c '%a %U' $keys $keys/arrive | tr '\n' ' ' | sed 's/ $//')"
sign_in amber
is "the first sign-in opens Doma Keys" "Open apps" "$(as ask wait Open)"
i=0
while [ -e $keys/arrive ] && [ $i -lt 100 ]; do sleep 0.1; i=$((i + 1)); done
is "it has taken in what the setup has left" no "$([ -e $keys/arrive ] && echo yes || echo no)"
is "this computer belongs to the other one" "Together { last: None, waits: true }" "$(as ask travel)"
is "the service has the folder" "700 doma-keys" "$(stat -c '%a %U' $keys)"
is "nobody else has anything in it" "" "$(find $keys ! -user doma-keys)"
systemctl restart doma-keys
is "it is the same after a restart" "Together { last: None, waits: true }" "$(as ask travel)"
journalctl -b -u doma-keys -o cat --no-pager -n 12
echo "the end"
systemctl poweroff
