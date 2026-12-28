# Stores the password of DOMA_OWNER for the next start, in DOMA_FILE. Control Panel starts this after a change and waits for its
# end (apps/lock/src/change.rs), so it ends well only if the disk has it. `doma-small-vm passwords` runs it, too.
set -eu
hash=$(gawk -F : -v user="$DOMA_OWNER" '$1 == user { print $2 }' /etc/shadow)
# Anything else means that there is no password right now, and that must not become permanent.
case $hash in
  '$'*) ;;
  *) exit 0 ;;
esac
folder=$(dirname "$DOMA_FILE")
if ! { [ -e "$DOMA_FILE" ] && [ "$(cat "$DOMA_FILE")" = "$hash" ]; }; then
  mkdir -p "$folder"
  echo "$hash" > "$DOMA_FILE.new"
  sync "$DOMA_FILE.new"
  mv "$DOMA_FILE.new" "$DOMA_FILE"
fi
# In any case: somebody may have stopped this one step before.
sync "$folder"
