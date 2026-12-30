echo 2 > /run/trial/patience
say "Doma as it is today"; B=/run/booted-system; $B/specialisation/before/bin/switch-to-configuration test > /tmp/shared/switch-1 2>&1
sign_in amber; sleep 2; as systemctl --user is-active oo7-daemon doma-keys-bus
printf sesame | as secret-tool store --label=Mail account mail; as secret-tool lookup account mail; echo " ($?)"
say "an update that has forgotten oo7"; $B/specialisation/forgets/bin/switch-to-configuration test 2>&1 | grep -i user; as systemctl --user is-active oo7-daemon doma-keys-bus; since=$(date +%s.%N); as timeout 30 secret-tool lookup account mail; echo " ($?)"; log 4
sign_out
say "again, with the unit of oo7 in the new one"; $B/specialisation/before/bin/switch-to-configuration test >/dev/null 2>&1; sign_in amber; sleep 2; as secret-tool lookup account mail; echo " ($?)"
$B/bin/switch-to-configuration test 2>&1 | grep -i user; as systemctl --user is-active oo7-daemon doma-keys-bus; as timeout 30 secret-tool lookup account mail; echo " ($?)"
say "passwd before the next sign-in"; printf 'amber\nhorse\nhorse\n' | as /run/wrappers/bin/passwd 2>&1 | tail -1; sleep 1; as secret-tool lookup account mail; echo " ($?)"
since=$(date +%s.%N)
say "the next sign-in"; sign_out; sign_in horse; sleep 3; as systemctl --user is-active oo7-daemon doma-keys-bus; log 8; as secret-tool lookup account mail; echo " ($?)"; ls -la /home/amber/.local/share/keyrings/v1
