# Starting, and going back by itself when a new version doesn't get as far as the greeter.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  bless = "${config.systemd.package}/lib/systemd/systemd-bless-boot";
in
{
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

  # The name in the boot menu, as in "Doma OS (Generation 12)". The ID stays, because NixOS' own programs look for it.
  system.nixos.distroName = "Doma OS";

  # Previous versions are never the way to a password.
  boot.initrd.systemd.emergencyAccess = lib.mkDefault false;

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
      # `indeterminate` is a version that is still being tried. Any other one stays: it was good before, or there is
      # nothing left to go back to.
      state=$(${bless} status) || state=unknown
      if [ "$state" = indeterminate ]; then
        echo "The greeter didn't start with this version. Trying again, or going back to the version before."
        systemctl --no-block reboot
      else
        echo "The greeter didn't start, and this version stays, because its state is $state."
      fi
    '';
  };

  systemd.tmpfiles.settings.doma."/run/doma-greeter".d = {
    user = "greeter";
    group = "greeter";
    mode = "0755";
  };
}
