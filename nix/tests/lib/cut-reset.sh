# Lets a test cut the power inside doma-root-reset, right before the new root gets its place. The old one has gone to the others
# by then, so there is none at all. Bash reads this first (BASH_ENV), so the script itself is the real one, letter by letter.
#
# It stops there with the kernel parameter `doma.cut`. Everything that was done until then gets to the disk first.
cut() {
  case $BASH_COMMAND in
    mv\ *root.new*)
      sync
      echo "<2>doma-root-reset waits for the power cut" > /dev/kmsg
      while :; do
        sleep 3600
      done
      ;;
  esac
}
case " $(</proc/cmdline) " in
  *\ doma.cut\ *)
    set -o functrace
    trap cut DEBUG
    ;;
esac
