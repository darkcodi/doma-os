# Doma Keys (docs/DOMA_KEYS.md): the system user of its service, the sockets in /run/doma-keys, and the password from PAM. The settings of SSH,
# Git, Cargo and gh are in doma-keys-ssh.nix and doma-keys-commands.nix, and those of Firefox in firefox.nix.
{
  config,
  lib,
  ...
}:
let
  inherit (config.doma) package setup owner;
  cfg = config.doma.keys;
  pam = "${config.security.pam.package}/lib/security";
  # Without a password, such as in the live image, there is nothing that could open it. `pam_exec` would ask for one.
  hasPassword = config.users.users.${owner}.hashedPassword != "";

  # **A right password jumps over everything up to `deny`,** also over Kerberos and whatever else this system lets people sign in with. With a
  # number that is too small, it would end at `deny`, and nobody could sign in any more.
  others = config.security.pam.services.login.rules.auth;
  isBetween = rule: rule.enable && rule.order > others.unix.order && rule.order <= others.deny.order;
  jump = toString (lib.count isBetween (lib.attrValues others));

  # A small program gets the password from PAM and hands it to the service. No code of Doma runs inside of greetd or `passwd`, and nobody asks
  # how it went. If it hangs, it ends after 3 seconds.
  hands = args: {
    order = 20000;
    control = "optional";
    modulePath = "${pam}/pam_exec.so";
    # After its arguments comes the program, so nothing else may stand there.
    args = lib.mkForce (
      args
      ++ [
        "expose_authtok"
        "quiet"
        "quiet_log"
        "${package}/bin/doma-keys-sign-in"
      ]
    );
  };
in
{
  options.doma.keys = {
    enable = lib.mkOption {
      type = lib.types.bool;
      default = setup.security.doma-keys or true;
      description = ''
        Whether Firefox, ssh, Git and gh use Doma Keys. The service itself is always there, because apps have no other place for their
        passwords.
      '';
    };
    closesWithScreen = lib.mkOption {
      type = lib.types.bool;
      default = setup.keys.close-with-screen or true;
      description = "Whether it closes when the screen locks.";
    };
    sockets = lib.mkOption {
      type = lib.types.attrsOf (
        lib.types.submodule {
          options = {
            user = lib.mkOption {
              type = lib.types.str;
              default = owner;
              description = "The only one beside root who can connect.";
            };
            path = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "In /run/doma-keys, if it isn't the name.";
            };
          };
        }
      );
      default = { };
      description = "Where the service answers. `services/keys/src/main.rs` knows the names.";
    };
  };

  config = lib.mkMerge [
    {
      doma.keys.sockets = {
        # PAM, with the password of a sign-in.
        sign-in.user = "root";
        owner = { };
      }
      // lib.optionalAttrs cfg.enable {
        ssh = { };
        # A room gets this folder and nothing else in there.
        firefox.path = "firefox/socket";
      };

      users.users.doma-keys = {
        description = "Doma Keys";
        isSystemUser = true;
        group = "doma-keys";
      };
      users.groups.doma-keys = { };

      # systemd makes them, so no program can take their place, and a password waits in there while the service still starts.
      systemd.sockets = lib.mapAttrs' (
        name: socket:
        lib.nameValuePair "doma-keys-${name}" {
          description = "Doma Keys, for ${name}";
          wantedBy = [ "sockets.target" ];
          socketConfig = {
            ListenStream = "/run/doma-keys/${if socket.path == null then name else socket.path}";
            FileDescriptorName = "socket-${name}";
            Service = "doma-keys.service";
            SocketUser = socket.user;
            SocketMode = "0600";
            DirectoryMode = "0755";
            # Without Doma Keys for programs, nothing may lead to a door that nobody opens. The others stay as long as the service does.
            RemoveOnStop =
              !lib.elem name [
                "owner"
                "sign-in"
              ];
          };
        }
      ) cfg.sockets;

      systemd.services.doma-keys = {
        description = "Keeps everything secret";
        requires = map (name: "doma-keys-${name}.socket") (lib.attrNames cfg.sockets);
        environment = {
          DOMA_OWNER = owner;
        }
        // lib.optionalAttrs (!cfg.closesWithScreen) { DOMA_KEYS_STAY_OPEN = "1"; };
        # Its key waits on the shelf of systemd meanwhile, so an update in the middle of a session asks for nothing.
        stopIfChanged = false;
        # **It never gives up starting again.** Otherwise a program that has found a way to end it takes all keys away until the next start of the
        # computer. It waits a little longer each time, and never as long as an app that asks for its password.
        startLimitIntervalSec = 0;
        serviceConfig = {
          Type = "notify";
          NotifyAccess = "main";
          ExecStart = "${package}/bin/doma-keys-service";
          User = "doma-keys";
          Restart = "on-failure";
          RestartSec = "200ms";
          RestartSteps = 5;
          RestartMaxDelaySec = "5s";
          StateDirectory = "doma-keys";
          StateDirectoryMode = "0700";
          # What Git has to know about the keys that sign. Everybody may read that.
          RuntimeDirectory = "doma-keys-git";
          RuntimeDirectoryMode = "0755";
          RuntimeDirectoryPreserve = "yes";
          UMask = "0077";
          FileDescriptorStoreMax = 8;
          FileDescriptorStorePreserve = "yes";

          # Nothing of it gets onto a disk by itself.
          # With 0, systemd would still write the words and the environment of a crash into the journal.
          LimitCORE = 1;
          MemorySwapMax = 0;
          # An import or the whole set at once needs the most. Argon2 takes 64 MB.
          MemoryMax = "768M";

          # It opens every secret, so it can do nothing else.
          CapabilityBoundingSet = "";
          DevicePolicy = "closed";
          IPAddressDeny = "any";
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
          ProtectProc = "invisible";
          ProtectSystem = "strict";
          RestrictAddressFamilies = "AF_UNIX";
          RestrictNamespaces = true;
          RestrictRealtime = true;
          # Not `RestrictSUIDSGID`: it turns off `openat2`, with which `crates/secrets` opens its files. Nobody in here has rights to give away.
          SystemCallArchitectures = "native";
          SystemCallErrorNumber = "EPERM";
          SystemCallFilter = [
            "@system-service"
            "~@privileged @resources"
          ];
        };
      };

      # What `passwd` writes takes about as long to try as Doma Keys itself, or it would be the easier place to guess the password.
      security.pam.services.passwd.rules.password.unix.settings.rounds = 8;
    }

    (lib.mkIf hasPassword {
      # greetd and the text consoles. **Only after the password was right:** `unix` jumps over `deny`, and `deny` ends it at once. So no wrong one
      # gets here, and none is ever used to make a new key.
      security.pam.services.login.rules.auth = {
        unix.control = lib.mkForce "[success=${jump} default=ignore]";
        deny.control = lib.mkForce "requisite";
        doma-keys = hands [ ];
        # Nothing before it says yes any more, so this has to.
        permit = {
          order = 20100;
          control = "required";
          modulePath = "${pam}/pam_permit.so";
        };
      };
      # `seteuid`, because the owner runs `passwd`, and the socket belongs to root.
      security.pam.services.passwd.rules.password.doma-keys = hands [ "seteuid" ];
    })
  ];
}
