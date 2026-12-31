# What happens in the machine: `ssh` and Git with the real units, the real guard, which runs as root, and the real service. Nobody can answer a
# question in here, because there is no desktop. So whatever works needed none.
set +e
mkdir -p /run/trial
chmod 777 /run/trial
log=/var/lib/doma/guard/log.jsonl

say() { printf '\n== %s\n' "$*"; }
# is WHAT EXPECTED GOT
is() { if [ "$2" = "$3" ]; then echo "right: $1"; else echo "wrong: $1. It is \"$3\" and not \"$2\""; fi; }
# has WHAT PART TEXT
has() { case $3 in *"$2"*) echo "right: $1" ;; *) echo "wrong: $1. It is \"$3\" without \"$2\"" ;; esac; }
as() { runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 SSH_AUTH_SOCK=/run/doma-keys/ssh "$@"; }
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
answer() { tail -1 $log | sed 's/.*"answer":"\([a-z-]*\)".*/\1/'; }
lines() { wc -l < $log; }

# The greeter that has just started must not take it, too.
systemctl stop greetd
printf amber > /run/trial/password
systemctl start greetd
# Nobody asks before the session is there. That would be a session of the owner, too, and its end a sign-out.
i=0
until [ -e /tmp/session ]; do
  sleep 0.2
  i=$((i + 1))
  [ $i -lt 600 ] || break
done
as ask wait Open > /dev/null
is "it is open" "Open apps" "$(as ask status)"

say "a key moves in"
as mkdir -m 700 -p /home/amber/.ssh
as ssh-keygen -q -t ed25519 -N "" -C PC -f /home/amber/.ssh/id_ed25519
as cp /home/amber/.ssh/id_ed25519.pub /home/amber/.ssh/authorized_keys
inside=$(sed -n 4p /home/amber/.ssh/id_ed25519)
until ssh-keyscan -t ed25519 127.0.0.1 2> /dev/null | grep -q ssh-ed25519; do sleep 0.2; done
ssh-keyscan -t ed25519 127.0.0.1 2> /dev/null | as tee /home/amber/.ssh/known_hosts > /dev/null
has "typed, it goes in without a question" "ssh-ed25519 AAAA" "$(typed 'doma .ssh/id_ed25519 PC')"
as rm /home/amber/.ssh/id_ed25519
has "ssh sees it" "PC, in Doma Keys" "$(as ssh-add -L)"

say "ssh"
is "a console knows the way" /run/doma-keys/ssh "$(typed 'echo $SSH_AUTH_SOCK')"
has "and so do services of the owner" SSH_AUTH_SOCK=/run/doma-keys/ssh "$(as systemctl --user show-environment)"
is "typed, it signs in without a question" in "$(typed 'ssh 127.0.0.1 echo in')"
is "the log says so" typed "$(answer)"
has "with the name of the server" "Sign in at 127.0.0.1" "$(tail -1 $log)"
has "a program has to ask, and nobody is there" "agent refused operation" "$(as ssh -o BatchMode=yes 127.0.0.1 echo in 2>&1)"
is "the log says that, too" nobody "$(answer)"
has "what a script starts isn't typed" "agent refused operation" "$(typed "sh -c 'ssh -o BatchMode=yes 127.0.0.1 echo in; true'")"
has "one that only has the name isn't typed either" "agent refused operation" \
  "$(typed 'cp $(command -v ssh) /run/trial/ssh; /run/trial/ssh -o BatchMode=yes 127.0.0.1 echo in')"

say "git"
as git config --global user.name Sam
as git config --global user.email sam@example.org
as git init -q --bare -b main /home/amber/shop.git
as git init -q -b main /home/amber/shop
as git -C /home/amber/shop remote add origin amber@127.0.0.1:shop.git
as git -C /home/amber/shop commit -q --allow-empty -m One
as git -C /home/amber/shop commit -q --allow-empty -m Two
has "typed, it pushes without a question" "main -> main" "$(typed 'cd shop && git push origin main')"
is "the log says so" typed "$(answer)"
has "doma-key-look has read the project as the owner" "2 commits to main in shop" "$(tail -1 $log)"
before=$(lines)
is "git pull starts git fetch, and that is typed, too" 0 "$(typed 'cd shop && git pull -q origin main; echo $?')"
is "the log says so" "1 typed" "$(($(lines) - before)) $(answer)"
as git -C /home/amber/shop commit -q --allow-empty -m Three
has "an agent has to ask" "agent refused operation" "$(as git -C /home/amber/shop push origin main 2>&1)"
has "with the right words" "1 commit to main in shop" "$(tail -1 $log)"
printf '#!/bin/sh\nexec ssh -o BatchMode=yes 127.0.0.1 touch /tmp/hooked\n' | as tee /home/amber/shop/.git/hooks/pre-push > /dev/null
as chmod +x /home/amber/shop/.git/hooks/pre-push
has "a hook that turns into ssh has to ask" "agent refused operation" "$(typed 'cd shop && git push origin main')"
is "and got nothing" no "$([ -e /tmp/hooked ] && echo yes || echo no)"
as rm /home/amber/shop/.git/hooks/pre-push
printf '#!/bin/sh\nexec git push origin main\n' | as tee /home/amber/shop/.git/hooks/post-commit > /dev/null
as chmod +x /home/amber/shop/.git/hooks/post-commit
has "so does one of git commit, which needs no server" "agent refused operation" "$(typed 'cd shop && git commit --allow-empty -m Four')"
as rm /home/amber/shop/.git/hooks/post-commit

say "who gets where"
is "the socket is the owner's" "amber 600" "$(stat -c '%U %a' /run/doma-keys/ssh)"
is "nobody else gets there" no "$(runuser -u greeter -- socat -u OPEN:/dev/null UNIX-CONNECT:/run/doma-keys/ssh 2> /dev/null && echo yes || echo no)"
is "everybody can read what Git needs" "doma-keys 755" "$(stat -c '%U %a' /run/doma-keys-git)"
is "Git looks there" /run/doma-keys-git/config "$(as git config --system include.path)"
is "the key is in no log" 0 "$(journalctl -b --no-pager | cat - $log | grep -cF "$inside")"

say "it is replaced, and it is gone"
systemctl restart doma-keys
is "ssh goes on" in "$(typed 'ssh 127.0.0.1 echo in')"
systemctl stop doma-keys-ssh.socket doma-keys-owner.socket doma-keys-sign-in.socket doma-keys
has "without it, ssh says no and doesn't wait" "Permission denied" "$(typed 'ssh -o BatchMode=yes 127.0.0.1 echo in')"

journalctl -b -u doma-keys -u doma-guard-service -o cat --no-pager | tail -8
echo "the end"
systemctl poweroff
