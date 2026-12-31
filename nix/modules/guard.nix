# The guard: asks the owner before a program becomes root, and keeps a log of it (docs/SECURITY.md, "Becoming root").
# `services/guard` has the program, and `crates/sudo-gate` its part in `sudo`.
{
  config,
  lib,
  ...
}:
let
  inherit (config.doma) package setup;
  cfg = config.doma.guard;
in
{
  options.doma.guard.asksForRoot = lib.mkOption {
    type = lib.types.bool;
    default = setup.security.ask-for-root or true;
    description = "Whether a program needs a click before it becomes root. What the owner types never does.";
  };

  config = lib.mkMerge [
    {
      # Protected files (docs/PROTECTED_FILES.md): the kernel asks small programs of the guard before somebody opens a file. Without this, it
      # takes them and never asks. NixOS has it by itself.
      warnings = lib.optional (
        !lib.elem "bpf" config.security.lsm
      ) "Protected files need \"bpf\" in security.lsm. Without it, every program can open them.";

      # It shows the questions. No program of the owner can look into its windows, change them or end them.
      users.users.doma-question = {
        description = "Shows Doma's questions";
        isSystemUser = true;
        group = "doma-question";
      };
      users.groups.doma-question = { };
      systemd.tmpfiles.settings.doma."/run/doma-question".d = {
        user = "doma-question";
        group = "doma-question";
        mode = "0700";
      };

      systemd.services.doma-guard-service = {
        description = "Asks what programs may do";
        wantedBy = [ "multi-user.target" ];
        # What is protected has to be so before the first program of the owner starts. It is ready after 5 seconds at most, and if it isn't,
        # or never starts at all, the sign-in comes all the same.
        before = [ "greetd.service" ];
        # That one moves files of shells away, and the guard would take it for a program that hides something.
        after = [ "doma-starts-boot.service" ];
        # Where the system has its programs and the files that it puts into the home folder itself.
        restartTriggers = [ config.environment.etc."doma/starts.json".source ];
        # systemd keeps the protection while the guard is gone, but only if it is restarted and not stopped in between.
        stopIfChanged = false;
        # Never give up: a program that could make it crash would turn the protection off otherwise. `systemctl stop` does turn it off.
        startLimitIntervalSec = 0;
        # Says which programs are real.
        path = [ config.nix.package ];
        serviceConfig = {
          Type = "dbus";
          BusName = "os.doma.Guard";
          ExecStart =
            "${package}/bin/doma-guard-service"
            + lib.optionalString cfg.asksForRoot " --polkit /run/doma-guard/polkit.sock";
          # Without it, programs get no answer but a no.
          Restart = "always";
          RestartSec = "100ms";
          RestartSteps = 10;
          RestartMaxDelaySec = "1min";
          TimeoutStartSec = "15s";
          # 18 for one protection, and there are two for a moment.
          FileDescriptorStoreMax = 128;
          NotifyAccess = "main";
          OOMScoreAdjust = -500;
          RuntimeDirectory = "doma-guard";
          # Which programs may open what until the computer starts again.
          RuntimeDirectoryPreserve = "restart";
          # polkit has to get to its socket in there, and the other one is only for root.
          RuntimeDirectoryMode = "0711";
          StateDirectory = "doma/guard";
          StateDirectoryMode = "0700";
          UMask = "0077";
          # What it needs of root: to look at every process, to get to the owner's desktop and files, to start the window as another user and
          # end it again, and to give the kernel its small programs.
          CapabilityBoundingSet = [
            "CAP_BPF"
            "CAP_DAC_OVERRIDE"
            "CAP_KILL"
            "CAP_PERFMON"
            "CAP_SETGID"
            "CAP_SETUID"
            "CAP_SYS_PTRACE"
          ];
          NoNewPrivileges = true;
          # It talks to the bus and to the desktop, and to nobody else.
          RestrictAddressFamilies = "AF_UNIX";
          IPAddressDeny = "any";
        };
      };
    }

    (lib.mkIf cfg.asksForRoot {
      # A program could type into the terminal it is in, and that would look as if the owner had. The kernel of NixOS has this off anyway.
      boot.kernel.sysctl."dev.tty.legacy_tiocsti" = 0;

      # `sudo` asks it after its own rules have said yes, for every command. What isn't named here are its usual parts.
      environment.etc."sudo.conf".text = ''
        Plugin doma_gate ${config.doma.build.sudoGate}/lib/libdoma_sudo_gate.so
      '';
    })
  ];
}
