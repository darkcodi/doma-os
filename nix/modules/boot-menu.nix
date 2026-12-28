# The versions in Doma's own menu, before one of them starts (`crates/boot-menu`). A picture shows for a second, and Space
# opens the menu. systemd-boot and everything in `boot.nix` stays behind it, and the firmware goes on with that if anything is
# wrong with the menu.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.doma.bootMenu;
  inherit (config.boot.loader) efi systemd-boot;
  # Without both there is nothing to put it before, as in the live system of an image.
  possible = systemd-boot.enable && efi.canTouchEfiVariables;
  inherit (config.doma.build) bootMenu;
  command = lib.getExe bootMenu.command;
  # Takes back what `versions` below has done, so that the builder of NixOS recognizes its files. Nothing in it can keep a
  # change from going on: at worst, the builder writes an entry anew.
  sentences = pkgs.writeShellScript "doma-before-switch" ''
    ${pkgs.coreutils}/bin/timeout 120 ${command} sentences ${efi.efiSysMountPoint} || true
  '';
  # Anybody can read this, because the partition isn't encrypted. So there is nothing in it about the owner or the computer
  # (docs/SECURITY.md, "What anybody can read").
  notes = pkgs.writeText "menu.conf" ''
    wait ${toString cfg.wait}
    ${lib.optionalString (cfg.scale != null) "scale ${toString cfg.scale}"}
  '';
in
{
  # Before the builder of this system, whoever starts it. The activation helper does the same before it goes to another one,
  # because that can be a Doma from before 0.2.3, which knows nothing of it.
  options.system.build.installBootLoader = lib.mkOption {
    apply =
      builder:
      if systemd-boot.enable then
        pkgs.writeShellScript "install-boot-loader" ''
          ${sentences}
          exec ${builder} "$@"
        ''
      else
        builder;
  };

  options.doma.bootMenu = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = possible;
      defaultText = "on a computer that starts with systemd-boot and may change the list of its firmware";
      description = ''
        Doma's own menu with the versions, in front of systemd-boot. Turning it off takes away everything that it has brought to
        the partition that the computer starts from, and to the list of the firmware.
      '';
    };
    wait = lib.mkOption {
      type = lib.types.ints.between 0 10000;
      default = 1000;
      description = "How long the first picture waits for a key that opens the menu, in milliseconds.";
    };
    scale = lib.mkOption {
      type = lib.types.nullOr lib.types.ints.positive;
      default = config.doma.startScale;
      defaultText = "doma.startScale";
      description = "How large everything is, in hundredths. Without it, the size suits the display.";
    };
    install = lib.mkOption {
      type = lib.types.str;
      internal = true;
      readOnly = true;
      default = "${command} install ${efi.efiSysMountPoint} ${notes} ${bootMenu.program}/doma-boot-menu.efi";
      description = "The command that puts it on the disk.";
    };
  };

  config = lib.mkMerge [
    (lib.mkIf systemd-boot.enable {
      # After the menu, so that there is one that can read them.
      boot.loader.systemd-boot.extraInstallCommands = lib.mkAfter ''
        if [ -z "''${menu_failed:-}" ]; then
          ${pkgs.coreutils}/bin/timeout 120 ${command} versions ${efi.efiSysMountPoint} || true
        fi
      '';
      # The activation helper runs it as /run/current-system/doma/before-switch.
      system.systemBuilderCommands = lib.mkAfter ''
        mkdir -p "$out/doma"
        ln -s ${sentences} "$out/doma/before-switch"
      '';
    })
    (lib.mkIf possible {
      # A new version of the system is worth more than a picture before it, so nothing in here can make a change fail.
      boot.loader.systemd-boot.extraInstallCommands = ''
        ${pkgs.coreutils}/bin/timeout 120 ${
          if cfg.enable then cfg.install else "${command} remove ${efi.efiSysMountPoint}"
        } || {
          menu_failed=yes
          echo "Doma's menu before the start isn't as it should be. The computer starts with systemd-boot in any case." >&2
        }
      '';
    })
    (lib.mkIf cfg.enable {
      assertions = [
        {
          assertion = possible;
          message = "doma.bootMenu needs systemd-boot, and boot.loader.efi.canTouchEfiVariables.";
        }
      ];
      # For whoever wants to have a look, or to turn it off at once (docs/ARCHITECTURE.md, "How a computer starts").
      environment.systemPackages = [
        bootMenu.command
        pkgs.efibootmgr
      ];
      # Most versions get their name after they were activated, with the commit. The activation helper then writes this list.
      systemd.paths.doma-boot-menu = {
        description = "Waits for a new name of a version";
        wantedBy = [ "multi-user.target" ];
        pathConfig = {
          # The helper makes this file after each new list, and `install.sh` takes it away before it reads the list. systemd looks
          # for it again whenever the service has ended. A list that changes while the service runs is nothing that it would see.
          PathExists = "/var/lib/doma/activation/versions-changed";
          # A helper from before an update is still running after it, and doesn't know that file.
          PathChanged = "/var/lib/doma/activation/versions";
          # If the file can't be taken away, it ends after 200 times and doesn't go on forever.
          TriggerLimitIntervalSec = "10min";
        };
      };
      systemd.services.doma-boot-menu = {
        description = "Takes the names of the versions to the menu before the start";
        # Also once in every start: a power cut can come between the list and the menu.
        wantedBy = [ "multi-user.target" ];
        after = [ "greetd.service" ];
        unitConfig = {
          RequiresMountsFor = efi.efiSysMountPoint;
          StartLimitIntervalSec = 0;
        };
        serviceConfig = {
          Type = "oneshot";
          # A failure isn't one of the system. The menu has numbers then.
          ExecStart = "-${command} names ${efi.efiSysMountPoint} ${notes}";
          TimeoutStartSec = 60;
        };
      };
    })
  ];
}
