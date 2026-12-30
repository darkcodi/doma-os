say "the newest password"; sign_in donkey; sleep 3; log 4; grep -c rounds /var/lib/doma-keys/slots.json
say "changed while it is closed"; sign_out; systemctl stop doma-keys; systemctl clean --what=fdstore doma-keys 2>&1; state 2>&1
since=$(date +%s.%N)
printf 'mule\nmule\n' | passwd amber 2>&1 | tail -1; sleep 2; log 3
sign_in mule; sleep 3; log 5; state
say "an app that asks now"; time as timeout 40 secret-tool lookup account mail; echo "($?)"
as busctl --user get-property org.freedesktop.secrets /org/freedesktop/secrets/collection/login org.freedesktop.Secret.Collection Locked
since=$(date +%s.%N)
say "the owner types the old one"; for one in horse donkey; do printf "unlock\n$one" | as socat -t9 - UNIX-CONNECT:/run/doma-keys/owner; done; as secret-tool lookup account mail; echo " ($?)"
