# Wi-Fi, Bluetooth and every other radio: whatever turned one off or on last also counts after a restart, before anybody has
# signed in. It isn't in the profile, because it belongs to this computer and this moment. `services/radio-keeper` says how.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  program = "${config.doma.package}/bin/doma-radio-keeper";
  kept = "/persistent/doma/radios";

  # After 99-systemd.rules, drop the request for the masked socket on /dev/rfkill.
  radioRules = pkgs.writeTextFile {
    name = "doma-radio-rules";
    destination = "/etc/udev/rules.d/99-z-doma-radios.rules";
    text = ''
      SUBSYSTEM=="misc", KERNEL=="rfkill", ENV{SYSTEMD_WANTS}=="systemd-rfkill.socket", ENV{SYSTEMD_WANTS}=""
    '';
  };

  # All that is left is the kernel's file with the switches, and the bus. There, NetworkManager and BlueZ know it as root.
  closed = {
    CapabilityBoundingSet = "";
    DeviceAllow = "/dev/rfkill rw";
    DevicePolicy = "closed";
    LockPersonality = true;
    MemoryDenyWriteExecute = true;
    MemoryMax = "32M";
    NoNewPrivileges = true;
    PrivateNetwork = true;
    PrivateTmp = true;
    ProtectClock = true;
    ProtectControlGroups = true;
    ProtectHome = true;
    ProtectHostname = true;
    ProtectKernelLogs = true;
    ProtectKernelModules = true;
    ProtectKernelTunables = true;
    ProtectProc = "invisible";
    ProtectSystem = "strict";
    RestrictAddressFamilies = "AF_UNIX";
    RestrictNamespaces = true;
    RestrictRealtime = true;
    RestrictSUIDSGID = true;
    SystemCallArchitectures = "native";
    SystemCallErrorNumber = "EPERM";
    SystemCallFilter = [
      "@system-service"
      "~@privileged"
    ];
    UMask = "0022";
  };
in
{
  # It would turn some of them as it remembers it.
  systemd.sockets.systemd-rfkill.enable = false;
  systemd.services.systemd-rfkill.enable = false;
  boot.initrd.services.udev.packages = [ radioRules ];
  services.udev.packages = [ radioRules ];

  # The service may write there and nowhere else, so somebody else has to make the folder.
  system.activationScripts.doma-radios = "install -d -m 0755 /persistent/doma ${kept}";

  systemd.services.doma-radio-keeper = {
    description = "Remembers which radios are off";
    wantedBy = [ "multi-user.target" ];
    # Both turn radios on.
    before = [
      "bluetooth.service"
      "NetworkManager.service"
    ];
    unitConfig.RequiresMountsFor = kept;
    serviceConfig = closed // {
      Type = "notify";
      ExecStart = program;
      ReadWritePaths = kept;
      Restart = "on-failure";
    };
  };

  # Right before BlueZ ends, because it turns off everything then.
  systemd.services.doma-keep-bluetooth = lib.mkIf config.hardware.bluetooth.enable {
    description = "Remembers that a program has turned off Bluetooth";
    wantedBy = [ "multi-user.target" ];
    after = [
      "bluetooth.service"
      "dbus.service"
      "doma-radio-keeper.service"
    ];
    serviceConfig = closed // {
      Type = "oneshot";
      RemainAfterExit = true;
      ExecStop = "${program} --bluetooth-ends";
      TimeoutStopSec = 10;
    };
  };
}
