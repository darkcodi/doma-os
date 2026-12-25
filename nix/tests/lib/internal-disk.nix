# A disk of 40 GB, for the options of a virtual machine. It is a file beside the folders of the machines of a test, and the
# first one that starts makes it. Only one of them can run at a time.
pkgs:
let
  disk = pkgs.writeShellScript "internal-disk" ''
    set -euo pipefail
    disk=$(realpath "$PWD/..")/internal.qcow2
    [ -e "$disk" ] || ${pkgs.qemu-utils}/bin/qemu-img create -q -f qcow2 "$disk" 40G
    echo "$disk"
  '';
in
{
  name = "internal";
  file = ''"$(${disk})"'';
  driveExtraOpts.cache = "unsafe";
  deviceExtraOpts.bootindex = "2";
}
