# What Doma Keys needs from the system: the user, the two sockets, the service, and the rules for PAM. It may become
# nix/modules/keys-service.nix.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.trial) programs owner;
  id = toString config.users.users.${owner}.uid;
  pam = "${config.security.pam.package}/lib/security";
  # Its own service may be missing or stuck, and the sign-in goes on (`optional`, and the program ends after 3 seconds).
  hand = order: args: {
    inherit order;
    control = "optional";
    modulePath = "${pam}/pam_exec.so";
    args = lib.mkForce (
      args
      ++ [
        "expose_authtok"
        "quiet"
        "quiet_log"
        "${programs}/bin/doma-keys-sign-in"
      ]
    );
  };
in
{
  options.trial = {
    programs = lib.mkOption { type = lib.types.path; };
    owner = lib.mkOption { type = lib.types.str; };
    answer = lib.mkOption {
      type = lib.types.str;
      default = "no";
    };
    enable = lib.mkOption {
      type = lib.types.bool;
      default = true;
    };
    carryOver = lib.mkOption {
      type = lib.types.bool;
      default = true;
    };
  };
  config = lib.mkMerge [
    (lib.mkIf config.trial.carryOver {
      # A switch stops services of the owner that the new system doesn't have, and that was all passwords of apps in the middle of a
      # session. So the unit of oo7 stays for one more version, and only nothing starts it any more. `passwd` still tells it.
      systemd.packages = [ pkgs.oo7-server ];
      systemd.user.services.oo7-daemon = {
        restartIfChanged = false;
        unitConfig.ConditionUser = owner;
        serviceConfig.ExecStart = [
          ""
          "${pkgs.oo7-server}/libexec/oo7-daemon"
        ];
      };
      security.pam.services.passwd.oo7.enable = true;
    })
    (lib.mkIf config.trial.enable {
      users.users.doma-keys = {
        isSystemUser = true;
        group = "doma-keys";
        description = "Doma Keys";
      };
      users.groups.doma-keys = { };

      # Only after the password was right: `unix` jumps over `deny`, and `deny` ends it at once. So no wrong password gets here,
      # and none is ever used to make a vault.
      security.pam.services.login.rules.auth = {
        unix.control = lib.mkForce "[success=1 default=ignore]";
        deny.control = lib.mkForce "requisite";
        doma-keys = hand 20000 [ ];
        permit = {
          order = 20100;
          control = "required";
          modulePath = "${pam}/pam_permit.so";
        };
      };
      # `seteuid`: the owner runs `passwd`, and the socket belongs to root.
      security.pam.services.passwd.rules.password.unix.control = lib.mkForce "requisite";
      security.pam.services.passwd.rules.password.unix.settings.minlen = 1;
      security.pam.services.passwd.rules.password.doma-keys = hand 20000 [ "seteuid" ];

      systemd.sockets = lib.genAttrs [ "doma-keys-sign-in" "doma-keys-owner" ] (name: {
        wantedBy = [ "sockets.target" ];
        socketConfig = {
          ListenStream = "/run/doma-keys/${lib.removePrefix "doma-keys-" name}";
          FileDescriptorName = lib.removePrefix "doma-keys-" name;
          Service = "doma-keys.service";
          SocketUser = if name == "doma-keys-owner" then owner else "root";
          SocketMode = "0600";
          DirectoryMode = "0755";
        };
      });
      systemd.services.doma-keys = {
        description = "Keeps everything secret";
        requires = [
          "doma-keys-sign-in.socket"
          "doma-keys-owner.socket"
        ];
        environment = {
          DOMA_OWNER = owner;
          DOMA_OWNER_ID = id;
          DOMA_KEYS_ANSWER = config.trial.answer;
        };
        serviceConfig = {
          ExecStart = "${programs}/bin/doma-keys-service";
          User = "doma-keys";
          StateDirectory = "doma-keys";
          StateDirectoryMode = "0700";
          FileDescriptorStoreMax = 2;
          FileDescriptorStorePreserve = "yes";
          NotifyAccess = "main";
          LimitCORE = 0;
          LimitMEMLOCK = "128M";
          MemorySwapMax = 0;
          MemoryMax = "256M";
          CapabilityBoundingSet = "";
          DevicePolicy = "closed";
          LockPersonality = true;
          MemoryDenyWriteExecute = true;
          NoNewPrivileges = true;
          PrivateDevices = true;
          PrivateNetwork = true;
          PrivateTmp = true;
          ProtectClock = true;
          ProtectControlGroups = true;
          ProtectHome = true;
          ProtectHostname = true;
          ProtectKernelLogs = true;
          ProtectKernelModules = true;
          ProtectKernelTunables = true;
          ProtectSystem = "strict";
          RestrictAddressFamilies = "AF_UNIX";
          RestrictNamespaces = true;
          RestrictRealtime = true;
          RestrictSUIDSGID = true;
          SystemCallArchitectures = "native";
          SystemCallErrorNumber = "EPERM";
          SystemCallFilter = [
            "@system-service"
            "~@privileged @resources"
          ];
          UMask = "0077";
        };
      };
      systemd.user.services.doma-keys-bus = {
        description = "Lets Doma Keys answer apps";
        wantedBy = [ "default.target" ];
        unitConfig.ConditionUser = owner;
        serviceConfig = {
          Type = "notify";
          ExecStart = "${programs}/bin/doma-keys-bus";
          Restart = "on-failure";
        };
      };
      # For an app that is faster than the session.
      services.dbus.packages = [
        (pkgs.writeTextDir "share/dbus-1/services/org.freedesktop.secrets.service" ''
          [D-BUS Service]
          Name=org.freedesktop.secrets
          Exec=/run/current-system/sw/bin/false
          SystemdService=doma-keys-bus.service
        '')
      ];
    })
  ];
}
