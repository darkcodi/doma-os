# Whether a driver of Doma's kernel misses firmware because of `nix/modules/firmware.nix`. Only those for data
# centers and for small boards with ARM processors (`wl…`) may.
{ pkgs, trimmed }:
let
  modules = pkgs.linuxPackages.kernel.modules or pkgs.linuxPackages.kernel;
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
  # Everything else is still there, also what no driver names.
  [ -z "$(find $ours -xtype l)" ]
  for one in amdgpu i915 xe nvidia intel iwlwifi-* rtw89 mt76* brcm ath11k ath12k mrvl/pcie8897_uapsta.bin qcom/sdx35; do
    ls -d $ours/$one > /dev/null
  done
  du --summarize --block-size=1M --dereference $all $ours | tee $out
''
