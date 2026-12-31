# What looks after the owner's files once a day: `services/lookout`. Each look is a service of its own, so one that fails or takes
# long doesn't touch the others.
{ config, lib, ... }:
let
  inherit (config.doma) owner package;
  # The name of the subcommand, and what it does in the words of the app Services.
  looks = {
    holes = "Looks for packages with known holes in your projects";
    keys = "Looks for keys that every program can read";
  };
  low = description: {
    inherit description;
    after = [ "doma-session.target" ];
    unitConfig.ConditionUser = owner;
    serviceConfig = {
      Type = "oneshot";
      # Behind everything else that wants the processor or the disk.
      Nice = 19;
      CPUSchedulingPolicy = "idle";
      IOSchedulingClass = "idle";
      TimeoutStartSec = "30min";
    };
  };
in
{
  systemd.user.services = lib.mapAttrs' (
    look: description:
    lib.nameValuePair "doma-lookout-${look}" (
      lib.recursiveUpdate (low description) {
        serviceConfig.ExecStart = "${package}/bin/doma-lookout ${look}";
      }
    )
  ) looks;

  systemd.user.timers = lib.mapAttrs' (
    look: description:
    lib.nameValuePair "doma-lookout-${look}" {
      inherit description;
      # The answer comes as a balloon, so it needs a desktop.
      wantedBy = [ "doma-session.target" ];
      partOf = [ "doma-session.target" ];
      # A while after the sign-in, and once a day for a computer that runs for weeks. The program itself remembers the day of its last
      # look and ends at once if that is today. `Persistent` can't do that, because systemd's own notes about it are gone after a
      # restart.
      timerConfig = {
        OnActiveSec = "10min";
        OnCalendar = "*-*-* 13:00:00";
        RandomizedDelaySec = "30min";
      };
    }
  ) looks;
}
