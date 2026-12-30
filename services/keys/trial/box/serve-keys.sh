export STATE_DIRECTORY=/home/amber/vault; mkdir -p $STATE_DIRECTORY /run/doma-keys
systemd-socket-activate -l /run/doma-keys/sign-in -l /run/doma-keys/owner --fdname=sign-in:owner -E STATE_DIRECTORY -E DOMA_OWNER=amber -E DOMA_OWNER_ID=0 -E DOMA_KEYS_ANSWER=$ANSWER /try/programs/bin/doma-keys-service &
until [ -S /run/doma-keys/owner ]; do :; done
printf amber | PAM_TYPE=auth PAM_USER=amber /try/programs/bin/doma-keys-sign-in
exec /try/programs/bin/doma-keys-bus
