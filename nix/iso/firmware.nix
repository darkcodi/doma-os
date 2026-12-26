# Firmware for a lightweight image: what networks, graphics and Bluetooth need. The rest is for servers and for sound, and is
# five times as much. The installed system has all that a PC needs.
{ runCommand, linux-firmware }:
runCommand "doma-image-firmware" { } ''
  from=${linux-firmware}/lib/firmware
  to=$out/lib/firmware
  mkdir -p $to
  cd $from
  for one in amdgpu ath3k-1.fw ath6k ath9k_htc ath10k ath11k ath12k brcm cypress e100 i915 intel/ibt-* intel/iwlwifi \
    iwlwifi-* mediatek mt76* mrvl/*.bin radeon realtek rt2* rt3* rt7* rtl_bt rtl_nic rtlwifi rtw88 rtw89 tigon xe; do
    if [ -e "$one" ]; then
      cp --recursive --no-dereference --no-preserve=mode --parents "$one" $to
    fi
  done
  # Links to what stayed behind.
  find $to -xtype l -delete
''
