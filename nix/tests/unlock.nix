# The dialog that asks for the passphrase of the disk (nix/splash), on a computer with a German keyboard
# (`crates/machines/src/tests/unlock.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  # On an American keyboard, `y` and `z` are the other way around, and `-` is where `/` is.
  passphrase = "zylinder-7";
  typed = "yzlinder/7";

  # Nothing is on it. It has to be opened before the computer goes on, and that is what this is about.
  locked = pkgs.runCommand "locked-disk" { nativeBuildInputs = [ pkgs.cryptsetup ]; } ''
    truncate --size=32M $out
    echo -n ${passphrase} | cryptsetup luksFormat --batch-mode --type luks2 --pbkdf argon2id --pbkdf-memory 65536 \
      --pbkdf-parallel 1 --pbkdf-force-iterations 4 --key-file - $out
  '';

  # What has to be on the display, pixel by pixel: the pictures of the theme on the grey of the dialog.
  expected =
    { boot, environment, ... }:
    pkgs.runCommand "expected" { nativeBuildInputs = [ pkgs.imagemagick ]; } ''
      mkdir $out
      own=${environment.etc."plymouth/doma".source}/100
      theme=${pkgs.lib.head boot.plymouth.themePackages}/share/plymouth/themes/doma/100
      for picture in $own/{computer,keyboard}.png $theme/ask.png $theme/start-[0-9].png; do
        magick $picture -background "#d4d0c8" -flatten -depth 8 $out/$(basename $picture .png).ppm
      done
    '';
in
{
  name = "doma-unlock";
  test = "unlock";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      services.xserver.xkb = {
        layout = lib.mkForce "de,us";
        variant = lib.mkForce ",";
      };
      boot.initrd.luks.devices.doma.device = "/dev/disk/by-id/virtio-locked";
      # The driver wants to see every message of the kernel. Whoever sits here doesn't.
      boot.consoleLogLevel = lib.mkForce 3;
      virtualisation.qemu.drives = [
        {
          name = "locked";
          file = "${locked}";
          driveExtraOpts = {
            format = "raw";
            snapshot = "on";
          };
          deviceExtraOpts.serial = "locked";
        }
      ];
    };

  facts =
    { nodes }:
    {
      inherit typed;
      expected = expected nodes.machine;
    };
}
