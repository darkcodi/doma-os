# What happens in the machine: `gh` with the real units, the real guard and the real service. Nobody can answer a question in here, because there
# is no desktop. So whatever works needed none.
set +e
mkdir -p /run/trial
chmod 777 /run/trial
touch /run/github

say() { printf '\n== %s\n' "$*"; }
# is WHAT EXPECTED GOT
is() { if [ "$2" = "$3" ]; then echo "right: $1"; else echo "wrong: $1. It is \"$3\" and not \"$2\""; fi; }
# has WHAT PART TEXT
has() { case $3 in *"$2"*) echo "right: $1" ;; *) echo "wrong: $1. It is \"$3\" without \"$2\"" ;; esac; }
as() { runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 "$@"; }
# Somebody signs in on a console, types this and leaves. What it printed comes out.
typed() {
  rm -f /run/trial/typed /run/trial/done
  {
    sleep 1
    printf '{ %s\n} > /run/trial/typed 2>&1; touch /run/trial/done\nexit\n' "$1"
    i=0
    until [ -e /run/trial/done ] || [ $i -gt 300 ]; do sleep 0.2; i=$((i + 1)); done
  } | timeout 90 socat - 'EXEC:login -f amber,pty,setsid,ctty,stderr' > /run/trial/console 2>&1
  cat /run/trial/typed 2> /dev/null || cat /run/trial/console
}

printf amber > /run/trial/password
systemctl restart greetd
as doma --version > /dev/null
i=0
until as doma keys status 2> /dev/null | grep -q '^Doma Keys is open'; do
  sleep 0.2
  i=$((i + 1))
  [ $i -lt 100 ] || break
done
is "it is open" "Doma Keys is open." "$(as doma keys status | head -1)"

say "somebody signs in with gh, and moves the token"
as mkdir -p /home/amber/.config/gh
printf 'github.com:\n    oauth_token: gho_madeup_12345\n    user: sam\n' | as tee /home/amber/.config/gh/hosts.yml > /dev/null
has "a program has to ask first" "Nobody answered" "$(as doma keys move gh 2>&1)"
has "typed, it is there at once" "Doma Keys has it now" "$(typed 'doma keys move gh')"
is "and stays in its file until the 24 words are typed" 1 "$(grep -c gho_madeup /home/amber/.config/gh/hosts.yml)"
# As if they were.
printf 'github.com:\n    oauth_token: kept-in-doma-keys\n    user: sam\n' | as tee /home/amber/.config/gh/hosts.yml > /dev/null
echo 'http_unix_socket: /run/doma-keys/gh' | as tee /home/amber/.config/gh/config.yml > /dev/null

say "gh"
is "nobody has started it yet" inactive "$(systemctl is-active doma-keys-gh)"
has "typed, it reads without a question" '"login":"sam"' "$(typed 'gh api user')"
is "GitHub got the token" "GET /user HTTP/1.1 [authorization: token gho_madeup_12345]" "$(tail -1 /run/github)"
is "its starter has started it, and it is active" active "$(systemctl is-active doma-keys-gh)"
has "a program has to ask" "Nobody answered" "$(as gh api user 2>&1)"
has "to delete asks, also if it was typed" "Nobody answered" "$(typed 'gh api -X DELETE repos/sam/shop')"
has "what a script starts isn't typed" "Nobody answered" "$(typed "sh -c 'gh api user; true'")"
is "GitHub heard of none of these" 1 "$(wc -l < /run/github)"
has "it is in the log" "gh api user" "$(tail -4 /var/lib/doma/guard/log.jsonl)"
is "and the token is in no log" 0 "$(journalctl -b --no-pager | cat - /var/lib/doma/guard/log.jsonl | grep -c gho_madeup)"

say "who gets where"
is "the socket is the owner's" "amber 600" "$(stat -c '%U %a' /run/doma-keys/gh)"
is "the owner doesn't get to the door with the token" no "$(as socat -u OPEN:/dev/null UNIX-CONNECT:/run/doma-keys/github 2> /dev/null && echo yes || echo no)"
is "nor does it have a file of the service" no "$(runuser -u doma-keys-github -- ls /var/lib/doma-keys > /dev/null 2>&1 && echo yes || echo no)"
is "nobody else gets to gh" no "$(runuser -u greeter -- socat -u OPEN:/dev/null UNIX-CONNECT:/run/doma-keys/gh 2> /dev/null && echo yes || echo no)"
pid=$(systemctl show -P MainPID doma-keys-gh)
is "the owner can't look into it" no "$(as cat "/proc/$pid/environ" > /dev/null 2>&1 && echo yes || echo no)"

say "git over https"
fill() { printf 'protocol=https\nhost=%s\n\n' "$1" | as env GIT_TERMINAL_PROMPT=0 git credential fill 2>&1; }
has "it asks for the token of gh" "Doma Keys: Nobody answered" "$(fill github.com)"
is "and is silent about other servers" 0 "$(fill gitlab.com | grep -c 'Doma Keys')"

say "it is replaced, and it is off"
systemctl restart doma-keys-gh
has "gh goes on" '"login":"sam"' "$(typed 'gh api user')"
systemctl stop doma-keys
has "without the service it says so" "Doma Keys" "$(systemctl stop doma-keys-github.socket doma-keys-owner.socket; typed 'gh api user')"

say "what systemd thinks of the unit"
systemd-analyze security doma-keys-gh --no-pager | tail -1
grep -h -E 'VmHWM' "/proc/$(systemctl show -P MainPID doma-keys-gh)/status"
journalctl -b -u doma-keys-gh -o cat --no-pager | tail -5
echo "the end"
systemctl poweroff
