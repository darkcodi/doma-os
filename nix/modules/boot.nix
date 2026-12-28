# Starting, and going back by itself when a new version doesn't get as far as the greeter.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  bless = "${config.systemd.package}/lib/systemd/systemd-bless-boot";
  inherit (config.system.nixos) release;
in
{
  imports = [
    # Each NixOS has a code name, which isn't one of Doma. NixOS lets nobody set it, but what comes out can be changed.
    { options.system.nixos.codeName = lib.mkOption { apply = _: "Doma"; }; }
  ];

  boot.loader = {
    systemd-boot = {
      enable = lib.mkDefault true;
      # A new version gets three starts. If none of them works, systemd-boot takes an earlier one.
      bootCounting.enable = lib.mkDefault true;
      # Each version has a kernel and an initrd there, and the partition has 1 GiB.
      configurationLimit = lib.mkDefault 20;
      # Whoever can change how the kernel starts needs no password.
      editor = false;
    };
    efi.canTouchEfiVariables = lib.mkDefault true;
    timeout = lib.mkDefault 3;
  };

  # What shows meanwhile (`splash.nix`).
  boot.plymouth.enable = lib.mkDefault true;

  # The name in the boot menu, as in "Doma OS (Generation 12)". The ID stays, because NixOS' own programs look for it.
  system.nixos = {
    distroName = "Doma OS";
    # Otherwise that name is in there, too.
    extraOSReleaseArgs = {
      VERSION = release;
      PRETTY_NAME = "Doma OS ${release}";
    };
    extraLSBReleaseArgs = {
      LSB_VERSION = release;
      DISTRIB_DESCRIPTION = "Doma OS ${release}";
    };
  };

  # systemd calls a start good before any desktop is up. So `boot-complete.target`, which decides that, also waits for the
  # greeter. It is only started for a version that hasn't proved itself yet: one that was good before is never checked
  # again, and can't restart the computer forever.
  systemd.services.doma-greeter-ready = {
    description = "Waits until the greeter has shown itself";
    requiredBy = [ "boot-complete.target" ];
    before = [ "boot-complete.target" ];
    after = [ "greetd.service" ];
    onFailure = [ "doma-boot-failed.service" ];
    restartIfChanged = false;
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
      TimeoutStartSec = 90;
      ExecStart = lib.getExe (
        pkgs.writeShellApplication {
          name = "doma-greeter-ready";
          runtimeInputs = [ pkgs.inotify-tools ];
          text = ''
            folder=/run/doma-greeter
            # The first lines say that the watch is there. Only from then on, looking once can't miss anything.
            coproc inotifywait --monitor --event create --event moved_to --format %f "$folder" 2>&1
            while read -r _ <&"''${COPROC[0]}"; do
              if [ -e "$folder/ready" ]; then
                exit 0
              fi
            done
            echo "Nothing watches $folder any more." >&2
            exit 1
          '';
        }
      );
    };
  };

  systemd.services.doma-boot-failed = {
    description = "Starts the computer again after a version that shows no greeter";
    serviceConfig.Type = "oneshot";
    script = ''
      # `indeterminate` is a version that still has tries left. `dirty` is one that is on its last try or has none any
      # more, and then starting again only helps if the menu has another version to go to. Any other version stays: it was
      # good before.
      state=$(${bless} status) || state=unknown
      again=
      if [ "$state" = indeterminate ]; then
        again=yes
      elif [ "$state" = dirty ]; then
        for entry in ${config.boot.loader.efi.efiSysMountPoint}/loader/entries/*.conf; do
          case $entry in
            *+0.conf | *+0-*.conf) ;;
            *) again=yes ;;
          esac
        done
      fi
      if [ -n "$again" ]; then
        echo "The greeter didn't start with this version. Trying again, or going back to the version before."
        systemctl --no-block reboot
      else
        echo "The greeter didn't start, and this version stays, because its state is $state."
      fi
    '';
  };

}
