# The versions in Doma's own menu, before one of them starts (`crates/boot-menu`). systemd-boot and everything in `boot.nix`
# stays behind it, and the firmware goes on with that if anything is wrong with the menu.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.doma.bootMenu;
  inherit (config.boot.loader) efi;
  notes = pkgs.writeText "menu.conf" ''
    look ${cfg.look}
    wait ${toString cfg.wait}
    computer ${config.doma.computer}
    ${lib.optionalString (cfg.scale != null) "scale ${toString cfg.scale}"}
  '';
in
{
  options.doma.bootMenu = {
    enable = lib.mkEnableOption "Doma's own menu with the versions, in front of systemd-boot";
    wait = lib.mkOption {
      type = lib.types.ints.unsigned;
      default = 1000;
      description = "How long the first picture waits for a key that opens the menu, in milliseconds.";
    };
    scale = lib.mkOption {
      type = lib.types.nullOr lib.types.ints.positive;
      default = null;
      description = "How large everything is, in hundredths. Without it, the size suits the display.";
    };
    look = lib.mkOption {
      type = lib.types.enum [
        "window"
        "whole"
        "houses"
      ];
      default = "houses";
      description = "Which of three proposals shows. Once the owner has chosen one, this goes away.";
    };
    install = lib.mkOption {
      type = lib.types.str;
      internal = true;
      readOnly = true;
      default = toString [
        (lib.getExe config.doma.build.bootMenu.install)
        "${config.doma.build.bootMenu.program}/doma-boot-menu.efi"
        notes
        efi.efiSysMountPoint
      ];
      description = "The command that puts it on the disk.";
    };
  };

  config = lib.mkIf cfg.enable {
    # A new version of the system is worth more than a picture before it, so nothing in here can make a change fail.
    boot.loader.systemd-boot.extraInstallCommands = ''
      ${cfg.install} ${lib.optionalString efi.canTouchEfiVariables "--register"} ||
        echo "Doma's menu couldn't be put on the disk. The one of systemd-boot shows instead." >&2
    '';
  };
}
