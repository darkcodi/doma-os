# Lets a test cut the power inside doma-root-reset, before any of its commands. Bash reads this first (BASH_ENV), so the
# script itself is the real one, letter by letter.
#
# The kernel parameter `doma.cut=7,3` stops before the 7th command and says so as the 3rd cut of the test. With
# `doma.cut=7,3,late`, everything that was done until then gets to the disk first. Without `late`, what is still in
# memory is lost, as in a real power cut.
#
# /run/doma-root-reset.commands lists the commands afterwards. The system still has it once it has started.
cut_count=0
cut_at=
cut_name=
cut_late=
for cut_word in $(</proc/cmdline); do
  case $cut_word in
    doma.cut=*) IFS=, read -r cut_at cut_name cut_late <<< "${cut_word#*=}" ;;
  esac
done

cut() {
  # Commands in $(…) change nothing on the disk.
  if [ "$BASH_SUBSHELL" != 0 ]; then
    return 0
  fi
  cut_count=$((cut_count + 1))
  echo "$cut_count $BASH_COMMAND" >> /run/doma-root-reset.commands
  if [ "$cut_count" = "$cut_at" ]; then
    if [ -n "$cut_late" ]; then
      sync
    fi
    echo "<2>doma-root-reset waits for power cut $cut_name before: $BASH_COMMAND" > /dev/kmsg
    while :; do
      sleep 3600
    done
  fi
}
set -o functrace
trap cut DEBUG
