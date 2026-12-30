sign_in amber; sign_out; echo 6 > /run/trial/patience
say "the service takes no connections"; mkdir -p /run/systemd/system/doma-keys.service.d; printf '[Service]\nExecStart=\nExecStart=/run/current-system/sw/bin/sleep infinity\n' > /run/systemd/system/doma-keys.service.d/stuck.conf; systemctl daemon-reload; systemctl restart doma-keys; sign_in amber
sign_out; rm -r /run/systemd/system/doma-keys.service.d; systemctl daemon-reload; systemctl restart doma-keys
say "no password, with pam_exec"; passwd -d amber; sign_in ""; log 4
sign_out
say "no password, without pam_exec"; cp --remove-destination "$(readlink -f /etc/pam.d/login)" /etc/pam.d/login; sed -i '/doma-keys-sign-in/d' /etc/pam.d/login; sign_in ""
