# The clean root: every boot starts with an empty one, and only what is in persistent storage comes back.
{
  config,
  lib,
  pkgs,
  utils,
  ...
}:
let
  cfg = config.doma.disk;
  disk = import ../disk.nix { inherit lib; };
  file-system = if cfg.encrypted then disk.opened else cfg.device;
in
{
  options.doma.disk = {
    device = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "The partition with the system. Null if whoever builds this system mounts things itself.";
    };
    encrypted = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Whether a passphrase opens it.";
    };
    boot = lib.mkOption {
      type = lib.types.nullOr lib.types.str;
      default = null;
      description = "The partition with the kernels. Null if something else starts them.";
    };
    mounts = lib.mkOption {
      type = lib.types.raw;
      readOnly = true;
      description = "What is mounted where. The same as `fileSystems`, which NixOS ignores in its own virtual machines.";
    };
  };

  config = lib.mkMerge [
    {
      doma.disk.mounts = disk.mounts {
        inherit file-system;
        inherit (cfg) boot;
      };
    }

    (lib.mkIf (cfg.device != null) {
      fileSystems = cfg.mounts;

      boot.initrd.supportedFilesystems.btrfs = true;
      boot.initrd.luks.devices = lib.mkIf cfg.encrypted {
        doma = {
          inherit (cfg) device;
          # An SSD has to know what is free, or it gets slower with time.
          allowDiscards = true;
          # Both queues only make sense for slow disks.
          bypassWorkqueues = true;
        };
      };

      boot.initrd.systemd.services.doma-root-reset =
        let
          unit = "${utils.escapeSystemdPath file-system}.device";
        in
        {
          description = "Starts with an empty root";
          wantedBy = [ "initrd.target" ];
          # Without it, the root could be the one from before, and nobody would hear about it.
          requiredBy = [ "sysroot.mount" ];
          before = [ "sysroot.mount" ];
          requires = [ unit ];
          after = [
            unit
            # A computer that wakes up from hibernation goes on before this, and still has files open on its root.
            "local-fs-pre.target"
          ];
          unitConfig.DefaultDependencies = false;
          serviceConfig = {
            Type = "oneshot";
            RemainAfterExit = true;
            ExecStart = "/bin/doma-root-reset ${lib.escapeShellArg file-system}";
          };
        };
      boot.initrd.systemd.extraBin.fallocate = "${pkgs.util-linux}/bin/fallocate";
      boot.initrd.systemd.extraBin.doma-root-reset = pkgs.writeScript "doma-root-reset" (
        "#!/bin/bash\n" + builtins.readFile ./root-reset.sh
      );

      # Where the previous roots are is the folder helper's business alone.
      systemd.tmpfiles.settings.doma."/run/doma".d = {
        user = "root";
        group = "root";
        mode = "0700";
      };

      # systemd would make subvolumes of its own on a Btrfs root, such as /var/lib/machines. A root with others inside
      # can't be erased in one step.
      systemd.services =
        lib.genAttrs
          [
            "systemd-tmpfiles-clean"
            "systemd-tmpfiles-resetup"
            "systemd-tmpfiles-setup"
            "systemd-tmpfiles-setup-dev"
            "systemd-tmpfiles-setup-dev-early"
          ]
          (_: {
            environment.SYSTEMD_TMPFILES_FORCE_SUBVOL = "0";
          });
    })

    {
      # System state. Kept folders of the owner are the folder helper's part.
      environment.persistence."/persistent/system" = {
        hideMounts = true;
        directories = [
          # Which user and group has which number. Without it, files could belong to somebody else after a restart.
          "/var/lib/nixos"
          "/var/lib/systemd"
          "/var/log"
          "/var/lib/NetworkManager"
          # What the activation helper has prepared, and how far an interrupted switch got.
          {
            directory = "/var/lib/doma/activation";
            mode = "0700";
          }
          {
            # What became root, and who allowed it.
            directory = "/var/lib/doma/guard";
            mode = "0700";
          }
          {
            directory = "/etc/NetworkManager/system-connections";
            mode = "0700";
          }
        ]
        # Everything secret. Without this line, it would be gone after a restart.
        ++ [
          {
            directory = "/var/lib/doma-keys";
            user = "doma-keys";
            group = "doma-keys";
            mode = "0700";
          }
        ]
        # The program of 1Password, if somebody has wanted it. Nothing secret, but 15 MB from the internet.
        ++ lib.optional config.doma.keys.enable {
          directory = "/var/lib/doma-keys-1password";
          user = "doma-keys-1password";
          group = "doma-keys-1password";
          mode = "0700";
        }
        ++ lib.optional config.hardware.bluetooth.enable {
          directory = "/var/lib/bluetooth";
          mode = "0700";
        }
        # The printers, and what still waits for them.
        ++ lib.optionals config.services.printing.enable [
          "/var/lib/cups"
          {
            directory = "/var/spool/cups";
            mode = "0710";
          }
        ]
        ++ lib.optional config.services.tailscale.enable {
          directory = "/var/lib/tailscale";
          mode = "0700";
        }
        # How fast a battery empties, so that the time that is left is right soon after a start, and whether charging stops early.
        ++ lib.optional config.services.upower.enable "/var/lib/upower";
        files = [ "/etc/machine-id" ];
      };
    }
  ];
}
