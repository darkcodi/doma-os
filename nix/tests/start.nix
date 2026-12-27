# From the light going on to the light going out, on a computer as the installer leaves it, with an encrypted disk and the
# display of a laptop (`crates/machines/src/tests/start.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  inherit (inputs.nixpkgs) lib;
  passphrase = "three houses";

  panel = import ./lib/panel.nix pkgs;
  hardware = {
    platform = pkgs.stdenv.hostPlatform.system;
    firmware = false;
    microcode = null;
    kernel-modules = [ ];
    initrd-modules = [
      "virtio_blk"
      "virtio_pci"
    ];
    graphics = [ "virtio_gpu" ];
    disk = [
      {
        device = "/dev/disk/by-partlabel/disk-doma-system";
        encrypted = true;
      }
    ];
    # Not what suits the display. From the unlock screen on, everything has this size.
    display = [
      {
        name = "Virtual-1";
        x = 0;
        y = 0;
        width = 1920;
        height = 1080;
        refresh = 60000;
        scale = 1.5;
      }
    ];
  };

  started =
    (lib.nixosSystem {
      system = null;
      modules = [
        inputs.self.nixosModules.default
        (import ./lib/in-a-test.nix { inherit desktop; })
        {
          doma = {
            setup = lib.importJSON ../checks/setup.json;
            computer = "thinkpad";
            inherit hardware;
            recorded."hardware.json" = builtins.toFile "hardware.json" (
              builtins.toJSON {
                computer = "thinkpad";
                inherit hardware;
              }
            );
            files = name: throw "This profile has no file named ${name}.";
            sources = lib.mkForce [ ];
            virtual = {
              size = "12G";
              passphrase = pkgs.writeText "passphrase" passphrase;
            };
          };
          # Only in the second start: something that nobody has words for.
          systemd.services.slow = {
            description = "Counts the photos";
            wantedBy = [ "multi-user.target" ];
            before = [ "greetd.service" ];
            unitConfig.ConditionPathExists = "/persistent/slow";
            serviceConfig = {
              Type = "oneshot";
              ExecStart = "${pkgs.coreutils}/bin/sleep 13";
            };
          };
          hardware.firmware = [ panel ];
          boot.initrd.extraFirmwarePaths = [ "edid/panel.bin" ];
          boot.kernelParams = [ "drm.edid_firmware=Virtual-1:edid/panel.bin" ];
          system.stateVersion = "26.11";
        }
      ];
    }).config;
in
{
  name = "doma-start";
  test = "start";
  nodes.machine = {
    imports = [ ./lib/whole-disk.nix ];
    system.build.diskoImages = lib.mkForce started.system.build.diskoImages;
    virtualisation = {
      cores = 2;
      memorySize = lib.mkForce 3072;
      # The system of this module never runs. It is the one on the disk that does.
      fileSystems = lib.mkOverride 40 {
        "/" = {
          device = "none";
          fsType = "tmpfs";
        };
      };
      qemu.options = [
        "-vga none"
        "-device virtio-vga,xres=1920,yres=1080"
        "-device virtio-tablet-pci"
      ];
    };
  };
  facts = { inherit passphrase; };
}
