# A usual Linux for apps from downloaded files: `/usr`, `/lib64` and what else an AppImage, a `.deb` or a `.rpm` expects to be
# there. NixOS has none of it. Only links are made here, and what they lead to comes from the binary cache.
#
# `doma-room run --root` puts it into the room of such an app. Programs from elsewhere look for libraries in `/etc/ld.so.cache`,
# and those of nixpkgs in the folder that `ld-etc` leads to. So the room puts a folder over that one, with a link to the same
# list, much as `buildFHSEnv` of nixpkgs does. An app with its own glibc has no list in `/etc`.
{ pkgs }:
let
  inherit (pkgs) lib;
  # nixpkgs follows what the makers of AppImage say about which libraries every Linux has.
  inherit (pkgs.appimageTools) defaultFhsEnvArgs;
  inherit
    (pkgs.buildFHSEnv (
      defaultFhsEnvArgs
      // {
        name = "doma-usual-linux";
        # Packages say what else they need, and nobody gets that for them. These are the usual ones.
        targetPkgs =
          pkgs:
          defaultFhsEnvArgs.targetPkgs pkgs
          ++ (with pkgs; [
            ayatana-ido
            libappindicator-gtk3
            libayatana-appindicator
            libayatana-indicator
            libdbusmenu
            libdecor
            libepoxy
            libnotify
            libxkbcommon
            nss
            # The windows of Tauri, which many small apps are made with.
            webkitgtk_4_1
            wayland
          ]);
      }
    ))
    fhsenv
    ;
in
pkgs.runCommandLocal "doma-usual-linux" { } ''
  mkdir $out
  cp -a --no-preserve=ownership ${fhsenv}/. $out/
  chmod u+w $out
  ln -s ${pkgs.stdenv.cc.libc}/etc $out/ld-etc
  chmod u+w $out/etc
  # The names in the list are those in the store. The room has them as well, and nothing has to be worked out in there.
  echo $out/usr/lib64 > $out/etc/ld.so.conf
  ${lib.getBin pkgs.stdenv.cc.libc}/bin/ldconfig -X -f $out/etc/ld.so.conf -C $out/etc/ld.so.cache
''
