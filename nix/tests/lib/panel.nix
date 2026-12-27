# What a display of a laptop says about itself (its EDID): 1920 by 1080 pixels on 34 by 19 centimeters, which would be 125%, and
# no name. The kernel takes it with `drm.edid_firmware=Virtual-1:edid/panel.bin`.
pkgs:
pkgs.runCommand "a-panel" { } ''
  mkdir -p $out/lib/firmware/edid
  printf '%b' "$(printf '\\x%s' \
    00 ff ff ff ff ff ff 00 30 ae ba 40 00 00 00 00 \
    00 1a 01 04 a5 22 13 78 e2 ee 95 a3 54 4c 99 26 \
    0f 50 54 00 00 00 01 01 01 01 01 01 01 01 01 01 \
    01 01 01 01 01 01 02 3a 80 18 71 38 2d 40 58 2c \
    45 00 54 be 10 00 00 18 00 00 00 10 00 00 00 00 \
    00 00 00 00 00 00 00 00 00 00 00 00 00 10 00 00 \
    00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 10 \
    00 00 00 00 00 00 00 00 00 00 00 00 00 00 00)" > edid
  sum=$(od -An -v -tu1 edid | tr -s ' \n' '\n' | awk '{ all += $1 } END { print (256 - all % 256) % 256 }')
  { cat edid; printf "\\x$(printf %02x "$sum")"; } > $out/lib/firmware/edid/panel.bin
  [ "$(stat --format=%s $out/lib/firmware/edid/panel.bin)" = 128 ]
''
