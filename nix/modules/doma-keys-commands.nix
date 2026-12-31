# The ways of `gh`, Cargo and Git over https to Doma Keys (docs/DOMA_KEYS.md, "Git, gh and SSH"). **`gh` and Cargo only go there once their
# token has moved,** because that writes a line into their own settings. So nothing here changes what somebody has.
{
  config,
  lib,
  ...
}:
let
  inherit (config.doma) package owner;
  helper = "${package}/bin/git-credential-doma";
in
{
  config = lib.mkIf config.doma.keys.enable {
    # The only part of Doma Keys with a network. It gets a token for one request, after the question.
    users.users.doma-keys-github = {
      description = "Doma Keys, between gh and GitHub";
      isSystemUser = true;
      group = "doma-keys-github";
    };
    users.groups.doma-keys-github = { };

    # Where it asks. Nobody else gets in there.
    doma.keys.sockets.github.user = "doma-keys-github";

    # Where `gh` comes, as `http_unix_socket` in its settings says.
    systemd.sockets.doma-keys-gh = {
      description = "Doma Keys, for gh";
      wantedBy = [ "sockets.target" ];
      socketConfig = {
        ListenStream = "/run/doma-keys/gh";
        SocketUser = owner;
        SocketMode = "0600";
        DirectoryMode = "0755";
        # `doma keys status` sees by this file that it is turned off.
        RemoveOnStop = true;
      };
    };

    # The first `gh` starts it, and after ten quiet minutes it ends.
    systemd.services.doma-keys-gh = {
      description = "Sends gh to GitHub without its token";
      requires = [ "doma-keys-gh.socket" ];
      after = [ "network.target" ];
      # A download goes on through an update, and the next start is the new one.
      restartIfChanged = false;
      # NixOS hands `network.proxy` only to its own services and to sessions.
      environment = config.networking.proxy.envVars;
      serviceConfig = {
        ExecStart = "${package}/bin/doma-keys-github";
        User = "doma-keys-github";
        UMask = "0077";
        # Not 0: then systemd still writes the environment of a crash into the journal, and a proxy can have a password.
        LimitCORE = 1;
        MemorySwapMax = 0;
        MemoryMax = "256M";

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
        ProtectSystem = "strict";
        # The internet, the names of servers, and the two sockets.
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
        ];
      };
    };

    # Git asks it before every other helper, and only where a server wants a password. It has something to say for a server that is in Doma
    # Keys, and is silent otherwise. A container can have this file and no programs of Doma.
    programs.git.config.credential.helper = lib.mkDefault "!test ! -x ${helper} || ${helper}";
  };
}
