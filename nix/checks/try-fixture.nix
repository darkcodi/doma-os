# A patch has no Try Doma binary. Only packaging tests and vm-from-linux
# need one. Reuse the last installer, without its launcher or image settings.
{ pkgs }:
let
  # GitHub release v0.2.6, asset 968373973. Change with the next installer.
  installer = pkgs.fetchurl {
    url = "https://github.com/darkcodi/doma-os/releases/download/v0.2.6/try-doma_0.2.6_amd64.deb";
    sha256 = "30a28c48c0fa32d7c88c47a4054a2e9b7f1c00b72eaaa1a6963ff448c02099ef";
  };
in
pkgs.runCommandLocal "doma-try-test-fixture"
  {
    nativeBuildInputs = [
      pkgs.dpkg
      pkgs.patchelf
    ];
  }
  ''
    dpkg-deb --extract ${installer} unpacked
    mkdir "$out"
    cp -r unpacked/usr/lib/doma-try/{bin,lib} "$out/"
    patchelf --set-interpreter "$out/lib/ld-linux-x86-64.so.2" \
      --set-rpath "$out/lib" "$out/bin/doma-try"
  ''
