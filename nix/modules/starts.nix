# Nothing starts by itself (docs/SECURITY.md): after a restart, only what the system declares or the owner has allowed starts from
# the home folder. `services/starts` says how.
#
# Nobody can be locked out by this: nothing requires these units, a failure is only a line in the journal, and after 25 seconds the
# start goes on without them.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) owner package setup;
  inherit (config.users.users.${owner}) home;
  program = "${package}/bin/doma-starts";
  isOn = setup.security.nothing-by-itself or true;
  # Belongs to root. What may start is in here.
  kept = "/persistent/doma/starts";

  closed = {
    LockPersonality = true;
    MemoryDenyWriteExecute = true;
    MemoryMax = "768M";
    NoNewPrivileges = true;
    PrivateDevices = true;
    PrivateNetwork = true;
    PrivateTmp = true;
    ProtectClock = true;
    ProtectControlGroups = true;
    ProtectHostname = true;
    ProtectKernelLogs = true;
    ProtectKernelModules = true;
    ProtectKernelTunables = true;
    ProtectSystem = "strict";
    RestrictAddressFamilies = "AF_UNIX";
    RestrictNamespaces = true;
    RestrictRealtime = true;
    SystemCallArchitectures = "native";
    SystemCallErrorNumber = "EPERM";
    SystemCallFilter = [ "@system-service" ];
    # The process that works in the home folder has the rights of the owner.
    CapabilityBoundingSet = [
      "CAP_KILL"
      "CAP_SETGID"
      "CAP_SETUID"
    ];
    ReadWritePaths = [
      kept
      home
    ];
    # A file there tells the session that there is something to say.
    RuntimeDirectory = "doma-starts";
    RuntimeDirectoryPreserve = true;
    UMask = "0022";
  };
in
{
  environment.etc."doma/starts.json".source = (pkgs.formats.json { }).generate "starts.json" {
    git = "${pkgs.git}/bin/git";
    # What Home Manager puts into the home folder comes from the system. Only a Doma build of one's own has it.
    declared = lib.optional (config.doma.home != [ ]) config.home-manager.users.${owner}.home-files;
  };

  # The services may write there and nowhere else, so somebody else has to make the folder.
  system.activationScripts.doma-starts = ''
    install -d -m 0755 /persistent/doma
    install -d -m 0700 ${kept}
  '';

  systemd.services = {
    # Before anything of the owner runs, so before going to another version as well: that one runs Git.
    doma-starts-boot = {
      description = "Puts away what would start by itself";
      wantedBy = [ "multi-user.target" ];
      after = [
        "doma-folders-boot.service"
      ]
      ++ lib.optional (config.doma.home != [ ]) "home-manager-${owner}.service";
      before = [
        "doma-arrival.service"
        "greetd.service"
        "systemd-user-sessions.service"
      ];
      unitConfig.RequiresMountsFor = [
        kept
        home
      ];
      # It is about the start of the computer, and that is over.
      restartIfChanged = false;
      serviceConfig = closed // {
        Type = "oneshot";
        RemainAfterExit = true;
        ExecStart = "-${program} ${if isOn then "boot" else "off"}";
        TimeoutStartSec = 20;
        TimeoutStopSec = 5;
      };
    };

    doma-starts = {
      description = "Brings back what was put away";
      restartIfChanged = false;
      serviceConfig = closed // {
        Type = "dbus";
        BusName = "os.doma.Starts";
        ExecStart = "${program} serve";
        # It finds out which program asks, and that belongs to somebody else.
        CapabilityBoundingSet = closed.CapabilityBoundingSet ++ [ "CAP_SYS_PTRACE" ];
      };
    };
  };

  systemd.user.services.doma-starts-tell = {
    description = "Says what was put away";
    wantedBy = [ "doma-session.target" ];
    after = [ "doma-session.target" ];
    unitConfig = {
      ConditionUser = owner;
      # Most starts have nothing to say, and then no program runs.
      ConditionPathExists = [
        "|/run/doma-starts/news"
        "|/run/doma-starts/unfinished"
      ];
    };
    serviceConfig = {
      Type = "oneshot";
      ExecStart = "${program} tell";
      Slice = "session.slice";
    };
  };
}
