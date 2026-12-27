# The clock. Its two settings count at once, because the session manager follows them (`services/session-manager/src/clock.rs`).
# So they aren't built in as the others are, and what counted last is kept here for the time after a restart, when nobody has
# signed in yet. A system that nobody has used so far takes what it was built with.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma.setup) system;
  kept = "/persistent/doma/clock";

  # Whoever sets these in Nix code of their own has decided, and what is in the profile doesn't count.
  has-zone = config.time.timeZone != null;
  has-internet-time = config.services.timesyncd.enable;

  # Exactly one of these two files is there. It is what `crates/platform/src/region.rs` reads.
  automatic = "${kept}/automatic";
  by-hand = "${kept}/by-hand";
  # A quick series of changes is no reason to stop following them.
  as-often-as-it-takes.StartLimitIntervalSec = 0;
in
{
  # At each start before systemd, and at each switch right after NixOS has put `/etc` in order. Coming from a system with a time
  # zone of its own, that also takes `/etc/localtime` away.
  system.activationScripts.doma-clock = lib.stringAfter [ "etc" ] ''
    install -d -m 0755 /persistent/doma ${kept}
    ${lib.optionalString (!has-zone) ''
      zone=$(cat ${kept}/zone 2> /dev/null || true)
      if [ -z "$zone" ] || [ ! -e "/etc/zoneinfo/$zone" ]; then
        zone=${lib.escapeShellArg system.time-zone}
      fi
      if [ "$(readlink /etc/localtime)" != "/etc/zoneinfo/$zone" ]; then
        ln -sfn "/etc/zoneinfo/$zone" /etc/localtime.new
        mv -fT /etc/localtime.new /etc/localtime
      fi
    ''}
    ${
      if has-internet-time then
        ''
          if [ ! -e ${automatic} ] && [ ! -e ${by-hand} ]; then
            touch ${if system.automatic-time or true then automatic else by-hand}
          fi
        ''
      else
        "rm -f ${automatic} ${by-hand}"
    }
  '';

  # Whoever changes one of them in `region.rs` asks for these. A path unit can't notice a new time zone, because it looks at
  # the file that the link leads to.
  systemd.services = lib.mkMerge [
    (lib.mkIf (!has-zone) {
      doma-keep-time-zone = {
        description = "Keeps a new time zone after a restart";
        unitConfig = as-often-as-it-takes;
        serviceConfig.Type = "oneshot";
        script = ''
          link=$(readlink /etc/localtime) || exit 0
          zone=''${link##*/zoneinfo/}
          if [ "$(cat ${kept}/zone 2> /dev/null)" = "$zone" ]; then
            exit 0
          fi
          echo "$zone" > ${kept}/zone.new
          sync ${kept}/zone.new
          mv -fT ${kept}/zone.new ${kept}/zone
          sync ${kept}
        '';
      };
    })
    # The switch for the time from the internet. `timedatectl set-ntp` would have to change `/etc/systemd/system` for it, and
    # that is in the Nix store.
    (lib.mkIf has-internet-time {
      systemd-timesyncd.unitConfig.ConditionPathExists = "!${by-hand}";
      doma-clock-automatic = {
        description = "Takes the time from the internet from now on";
        unitConfig = as-often-as-it-takes;
        serviceConfig.Type = "oneshot";
        script = ''
          [ -e ${automatic} ] || mv -fT ${by-hand} ${automatic}
          sync ${kept}
          systemctl start systemd-timesyncd.service
        '';
      };
      doma-clock-by-hand = {
        description = "Leaves the clock to the owner from now on";
        # Its file is there before it has started the service, and somebody may be quick enough to turn it off in between.
        after = [ "doma-clock-automatic.service" ];
        unitConfig = as-often-as-it-takes;
        serviceConfig.Type = "oneshot";
        # The file comes last: whoever waits for it can set the clock then.
        script = ''
          systemctl stop systemd-timesyncd.service
          [ -e ${by-hand} ] || mv -fT ${automatic} ${by-hand}
          sync ${kept}
        '';
      };
    })
  ];
}
