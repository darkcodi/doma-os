# Between Doma Keys and 1Password (docs/DOMA_KEYS.md, "The same as 1Password"): a system user of its own, and a program that runs only while
# Doma Keys is open and somebody has turned this on in Tools › 1Password….
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) package;
  name = "doma-keys-1password";
  # The program of 1Password is unfree, so it is in no system and no image. This only says where 1Password has it and what it has to be, and each
  # computer fetches it by itself once its owner has chosen a way that needs it. Without its context, nothing of that gets built.
  op = pkgs._1password-cli.src;
  says = builtins.unsafeDiscardStringContext;
  loader = "ld-linux-x86-64.so.2";
in
{
  config = lib.mkIf config.doma.keys.enable {
    users.users.${name} = {
      description = "Doma Keys, between it and 1Password";
      isSystemUser = true;
      group = name;
    };
    users.groups.${name} = { };

    # The app of 1Password lets one program of the owner in, `doma-keys-link`. With this, no other one can get into that. The kernel has it
    # like this already, and the way through the app depends on it.
    boot.kernel.sysctl."kernel.yama.ptrace_scope" = lib.mkDefault 1;

    systemd.sockets.${name} = {
      description = "Doma Keys, for 1Password";
      wantedBy = [ "sockets.target" ];
      # Only the service connects, and it has a pace of its own. After too many starts, nobody could until the next start of the computer.
      socketConfig = {
        ListenStream = "/run/doma-keys/1password";
        SocketUser = "doma-keys";
        SocketMode = "0600";
        DirectoryMode = "0755";
        TriggerLimitIntervalSec = 0;
      };
      unitConfig.StartLimitIntervalSec = 0;
    };

    # One connection, one start. When the service hangs up, this ends, and everything that `op` has left behind goes with it.
    systemd.services.${name} = {
      description = "Keeps Doma Keys the same as 1Password";
      requires = [ "${name}.socket" ];
      after = [ "network.target" ];
      # The next opening of Doma Keys starts the new one.
      restartIfChanged = false;
      startLimitIntervalSec = 0;
      # NixOS hands `network.proxy` only to its own services and to sessions.
      environment = config.networking.proxy.envVars // {
        DOMA_OP_ADDRESS = says op.url;
        DOMA_OP_HASH = says op.outputHash;
      };
      serviceConfig = {
        ExecStart = "${package}/bin/doma-keys-1password";
        User = name;
        UMask = "0077";
        # The settings of `op`, with the Secret Key in them, and its session. Never on a disk, and gone with the unit.
        RuntimeDirectory = name;
        RuntimeDirectoryMode = "0700";
        # `op` itself.
        StateDirectory = name;
        StateDirectoryMode = "0700";
        # The daemon of `op` would stay for a day.
        KillMode = "control-group";
        TimeoutStopSec = 2;
        # `op` is made for other systems, and looks for its loader there.
        TemporaryFileSystem = "/lib64:ro";
        BindReadOnlyPaths = "${pkgs.glibc}/lib/${loader}:/lib64/${loader}";

        # With 0, systemd would write the arguments and the environment of a crash into the journal, and there are secrets in both.
        LimitCORE = 1;
        MemorySwapMax = 0;
        MemoryMax = "512M";

        CapabilityBoundingSet = "";
        DevicePolicy = "closed";
        LockPersonality = true;
        MemoryDenyWriteExecute = true;
        NoNewPrivileges = true;
        PrivateDevices = true;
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
        # The internet, the names of servers, when there is a network, and the two connections.
        RestrictAddressFamilies = [
          "AF_INET"
          "AF_INET6"
          "AF_NETLINK"
          "AF_UNIX"
        ];
        RestrictNamespaces = true;
        RestrictRealtime = true;
        RestrictSUIDSGID = true;
        SystemCallArchitectures = "native";
        SystemCallErrorNumber = "EPERM";
        SystemCallFilter = [
          "@system-service"
          "~@privileged @resources"
          # It hides what it tells `op` from everybody who looks at the arguments of programs. That takes these two, at its own child.
          "ptrace"
          "process_vm_readv"
        ];
      };
    };
  };
}
