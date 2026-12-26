# Whether a driver of a kernel misses firmware because of `nix/modules/firmware.nix`. Only those for data centers and for
# small boards with ARM processors (`wl…`) may.
{ pkgs, kernel }:
let
  trimmed = pkgs.callPackage ../modules/firmware.nix { inherit kernel; };
  modules = kernel.modules or kernel;
in
pkgs.runCommand "doma-firmware" { nativeBuildInputs = [ pkgs.kmod ]; } ''
  all=${pkgs.linux-firmware}/lib/firmware
  ours=${trimmed}/lib/firmware
  find ${modules}/lib/modules -name '*.ko*' | sort | while read -r module; do
    for name in $(modinfo --field firmware "$module"); do
      # Some names are patterns.
      for file in $all/$name; do
        [ -e "$file" ] || continue
        [ -e "$ours/''${file#$all/}" ] || basename "$module" | cut -d. -f1
      done
    done
  done | sort -u > missing
  cat missing
  printf '%s\n' mlxsw_spectrum nfp qed wl1251 wl12xx wl18xx > expected
  diff expected missing

  # Wi-Fi from Intel: counts down as the driver does, for every chip there is, from every number that it starts with. What
  # it finds first has to be the same file as before.
  first() { # folder, chip, highest number, `c` or nothing
    for ((n = $3; n >= 0; n--)); do
      [ -e "$1/$2-$4$n.ucode" ] && echo "$2-$4$n" && return
    done
    [ -z "$4" ] || first "$1" "$2" 101 ""
  }
  known=$(modinfo --field firmware "$(find ${modules}/lib/modules -name 'iwlwifi.ko*')")
  starts() { # beginning of the name, `c` or nothing
    grep -oP "^(.*/)?$1-$2\K\d+(?=\.ucode)" <<< "$known" | sort --unique || true
  }
  chips=0
  for chip in $(find $all -name 'iwlwifi-*.ucode' -printf '%f\n' | sed -E 's/-c?[0-9]+\.ucode//' | sort --unique); do
    for kind in "" c; do
      # The driver doesn't list every chip.
      numbers=$(starts $chip "$kind")
      [ -n "$numbers" ] || numbers="$(starts '.*' "$kind") $([ -n "$kind" ] || echo 101)"
      for number in $numbers; do
        before=$(first $all $chip $number "$kind")
        after=$(first $ours $chip $number "$kind")
        [ "$before" = "$after" ] || { echo "$chip from $kind$number: $before became $after"; exit 1; }
      done
    done
    chips=$((chips + 1))
  done
  echo "$chips Wi-Fi chips from Intel find what they found before"
  [ "$chips" -gt 40 ]

  # Everything else is still there, also what no driver names.
  [ -z "$(find $ours -xtype l)" ]
  for one in amdgpu i915 xe nvidia intel iwlwifi-* rtw89 mt76* brcm ath11k ath12k mrvl/pcie8897_uapsta.bin qcom/sdx35; do
    ls -d $ours/$one > /dev/null
  done
  du --summarize --block-size=1M --dereference $all $ours | tee $out
''
