say "after a restart"; sign_in amber; sleep 3; log 5; as secret-tool lookup account new; echo " ($?)"
since=$(date +%s.%N)
say "the service is replaced"; systemctl restart doma-keys; sleep 1.5; state; log 6; as secret-tool lookup account mail; echo " ($?)"
since=$(date +%s.%N)
say "the service is killed"; systemctl kill -s KILL doma-keys; sleep 1.5; state; log 5
since=$(date +%s.%N)
say "passwd by the owner"; printf 'amber\nhorse\nhorse\n' | as /run/wrappers/bin/passwd 2>&1 | tail -3; sleep 2; log 3
since=$(date +%s.%N)
say "passwd with a wrong old one"; printf 'ember\nhorse2\nhorse2\n' | as /run/wrappers/bin/passwd 2>&1 | tail -2; sleep 1; log 3
since=$(date +%s.%N)
say "sudo passwd amber"; printf 'donkey\ndonkey\n' | as sudo passwd amber 2>&1 | tail -2; sleep 2; log 3; grep -c rounds /var/lib/doma-keys/slots.json
