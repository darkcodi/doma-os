# Firmware for PCs: all of linux-firmware except the large folders for chips that a PC with an Intel or AMD processor never
# has. They were half of it, and nearly a sixth of an image to start from. `nix/checks/firmware.nix` asks the drivers.
{
  lib,
  runCommand,
  linux-firmware,
}:
let
  # Below `lib/firmware`, as the shell matches them.
  left-out = [
    # Phones, tablets and laptops with ARM processors. The modems in there (`sdx…`) are also in other laptops.
    "qcom/[!s]*"
    "qcom/s[!d]*"
    "qcom/sd[!x]*"
    # Small boards with ARM processors.
    "ti-connectivity"
    # Network cards and switches in data centers.
    "dpaa2"
    "mellanox"
    "mrvl/cpt*"
    "mrvl/prestera"
    "netronome"
    "qed"
  ];
in
runCommand "linux-firmware-${linux-firmware.version}"
  {
    inherit (linux-firmware) version;
    pname = "linux-firmware";
    meta = removeAttrs linux-firmware.meta [ "position" ];
    preferLocalBuild = true;
  }
  ''
    mkdir -p $out/lib
    cp --recursive --no-dereference --no-preserve=mode ${linux-firmware}/lib/firmware $out/lib/firmware
    cd $out/lib/firmware
    rm -rf ${lib.concatStringsSep " " left-out}
    # The same file is in there once, and links stand for the others. Some lead to what has just gone.
    find . -xtype l | while read -r link; do
      [ -e "${linux-firmware}/lib/firmware/$link" ] || continue
      rm "$link"
      cp --dereference --no-preserve=mode "${linux-firmware}/lib/firmware/$link" "$link"
    done
  ''
