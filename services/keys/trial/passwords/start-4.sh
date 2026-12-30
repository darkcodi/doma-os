say "before anybody has signed in"; state; 
say "SSH with a key"; mkdir -p /home/amber/.ssh; ssh-keygen -q -t ed25519 -N '' -f /root/key; cp /root/key.pub /home/amber/.ssh/authorized_keys; chown -R amber /home/amber/.ssh; chmod 700 /home/amber /home/amber/.ssh
since=$(date +%s.%N); ssh -i /root/key -o StrictHostKeyChecking=no amber@localhost 'printf "state\n" | socat -t9 - UNIX-CONNECT:/run/doma-keys/owner; time timeout 40 secret-tool lookup account mail; echo "($?)"' 2>&1; log 12
say "and then somebody signs in"; sign_in mule; sleep 2; log 4
sign_out
say "the service takes no connections"; mkdir -p /run/systemd/system/doma-keys.service.d; printf '[Service]\nExecStart=\nExecStart=/run/current-system/sw/bin/sleep infinity\n' > /run/systemd/system/doma-keys.service.d/stuck.conf; systemctl daemon-reload; systemctl restart doma-keys; sign_in mule; sleep 1
sign_out
say "it can't start"; printf '[Service]\nExecStart=\nExecStart=/run/current-system/sw/bin/false\n' > /run/systemd/system/doma-keys.service.d/stuck.conf; systemctl daemon-reload; systemctl restart doma-keys; sign_in mule; systemctl is-failed doma-keys doma-keys-sign-in.socket
sign_out
say "no socket at all"; systemctl stop doma-keys-sign-in.socket doma-keys-owner.socket; rm -f /run/doma-keys/*; sign_in mule
sign_out
say "the program is missing"; sed -i 's#[^ ]*/bin/doma-keys-sign-in#/nix/store/gone/bin/doma-keys-sign-in#' /etc/pam.d/login 2>/dev/null || { cp --remove-destination "$(readlink -f /etc/pam.d/login)" /etc/pam.d/login; sed -i 's#[^ ]*/bin/doma-keys-sign-in#/nix/store/gone/bin/doma-keys-sign-in#' /etc/pam.d/login; }; grep -c gone /etc/pam.d/login; sign_in mule
sign_out
say "an account without a password"; passwd -d amber; grep ^amber /etc/shadow; sign_in ""
