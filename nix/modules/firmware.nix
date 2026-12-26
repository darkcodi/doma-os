# Firmware for PCs: all of linux-firmware except the large folders for chips that a PC with an Intel or AMD processor never
# has, and old versions. `nix/checks/firmware.nix` asks the drivers.
{
  lib,
  runCommand,
  kmod,
  linuxPackages,
  linux-firmware,
  kernel ? linuxPackages.kernel,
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
    nativeBuildInputs = [ kmod ];
  }
  ''
    mkdir -p $out/lib
    cp --recursive --no-dereference --no-preserve=mode ${linux-firmware}/lib/firmware $out/lib/firmware
    cd $out/lib/firmware
    rm -rf ${lib.concatStringsSep " " left-out}

    # Wi-Fi from Intel has up to ten versions for each chip. The driver starts with the newest one it knows and counts down
    # until there is a file (`iwl_request_firmware`). Newer chips also have a second kind of number, `c99`, and below those
    # the driver goes on with 101. It doesn't list every chip, so the others keep what any of its starts would lead to.
    modinfo --field firmware "$(find ${kernel.modules or kernel}/lib/modules -name 'iwlwifi.ko*')" > ../known
    find . -name 'iwlwifi-*.ucode' -printf '%f\n' | sort --unique > ../there
    awk '
      { sub(/.*\//, "") }
      !match($0, /-c?[0-9]+\.ucode$/) { next }
      {
        chip = substr($0, 1, RSTART - 1); number = substr($0, RSTART + 1)
        kind = sub(/^c/, "", number) ? "c" : ""; number += 0
      }
      FNR == NR {
        listed[chip, kind] = number; starts[kind, number]
        if (kind == "c") starts["", 101]
        next
      }
      { files[$0]; chips[$0] = chip; kinds[$0] = kind; numbers[$0] = number }
      function keep(chip, kind, start,    file, best) {
        for (file in files)
          if (chips[file] == chip && kinds[file] == kind && numbers[file] <= start)
            if (best == "" || numbers[file] > numbers[best]) best = file
        kept[best]
      }
      END {
        for (file in files) {
          chip = chips[file]; kind = kinds[file]
          if ((chip, kind) in listed) { keep(chip, kind, listed[chip, kind]); continue }
          for (start in starts) { split(start, part, SUBSEP); if (part[1] == kind) keep(chip, kind, part[2] + 0) }
        }
        for (file in files) if (!(file in kept)) print file
      }
    ' ../known ../there > ../old
    [ -s ../known ] && [ -s ../old ]
    while read -r name; do
      find . -name "$name" -delete
    done < ../old
    rm ../known ../there ../old

    # The same file is in there once, and links stand for the others. Some lead to what has just gone.
    find . -xtype l | while read -r link; do
      [ -e "${linux-firmware}/lib/firmware/$link" ] || continue
      rm "$link"
      cp --dereference --no-preserve=mode "${linux-firmware}/lib/firmware/$link" "$link"
    done
  ''
