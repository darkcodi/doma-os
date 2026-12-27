# The clock of a real computer. A time zone in the profile counts at once and without a build, and it is there after a restart
# before anybody has signed in. The same goes for the switch that says whether the time comes from the internet. Without it,
# the owner sets the clock.
#
# `before` is a system from before there was `nix/modules/clock.nix`, with a time zone built in. An owner's own Nix code can
# still build one in.
{
  pkgs,
  nixosSystem,
  package,
}:
let
  inherit (pkgs) lib;

  inside = ''
    kept=/persistent/doma/clock
    system=$(readlink -f /run/current-system)
    trap '[ $? = 0 ] || { journalctl --boot --no-pager > /tmp/xchg/journal; systemctl --no-block poweroff; }' EXIT

    is() { # what it is, and what it should be
      [ "$1" = "$2" ] || { echo "\"$1\" should be \"$2\""; exit 1; }
    }
    becomes() { # what says it, and what it should be. Looks again after each change in these folders, for a minute at most
      until [ "$($1)" = "$2" ]; do
        inotifywait -qq --timeout 60 --event create,delete,moved_to /etc $kept || is "$($1)" "$2"
      done
    }
    zone() { basename "$(readlink /etc/localtime)"; }
    kept-zone() { basename "$(cat $kept/zone 2> /dev/null)"; }
    switch() { [ -e $kept/by-hand ] && echo off || echo on; }
    internet() { systemctl show -P ActiveState systemd-timesyncd.service; }
    amber() {
      runuser -u amber -- env HOME=/home/amber XDG_RUNTIME_DIR=/run/user/1000 \
        DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus "$@"
    }
    # What `Region::set_time` in crates/platform asks for.
    two-hours-later() {
      local timedate=org.freedesktop.timedate1
      amber busctl --system call $timedate /org/freedesktop/timedate1 $timedate SetTime xbb \
        $((($(date +%s) + 7200) * 1000000)) false false
    }

    if [ -e /persistent/restarted ]; then
      echo "After a restart, both are there before anybody has signed in."
      is "$(systemctl is-active greetd.service)" inactive
      is "$(zone)" Tokyo
      is "$(internet)" inactive
      touch /tmp/xchg/good
      systemctl --no-block poweroff
      exit
    fi

    echo "After an update from a system with a time zone built in, the right one is there at once."
    is "$(zone)" Lisbon
    $system/specialisation/before/bin/switch-to-configuration test
    is "$(zone)" New_York
    rm -r $kept
    $system/bin/switch-to-configuration test
    is "$(zone)" Lisbon
    is "$(internet)" active

    echo "A time zone in the profile counts at once, and nothing has to be built."
    systemctl start greetd.service user@1000.service
    amber gdbus wait --session --timeout 60 os.doma.Session
    amber busctl --user call os.doma.Profile /os/doma/Profile os.doma.Profile1 Create ss "My desktop" vm
    # A new profile begins with the time zone that is there, and doesn't change it.
    is "$(amber doma profile get system.time-zone)" Europe/Lisbon
    amber doma profile set system.time-zone Asia/Tokyo
    becomes zone Tokyo
    becomes kept-zone Tokyo

    echo "The clock is set by hand once the time doesn't come from the internet."
    if two-hours-later; then exit 1; fi
    amber doma profile set system.automatic-time false
    becomes switch off
    is "$(internet)" inactive
    before=$(date +%s)
    two-hours-later
    [ $(($(date +%s) - before)) -ge 7200 ]
    amber doma profile set system.automatic-time true
    becomes switch on
    systemctl start doma-clock-automatic.service
    is "$(internet)" active
    amber doma profile set system.automatic-time false
    becomes switch off

    echo "A time zone that is built in wins, and the log says so."
    $system/specialisation/before/bin/switch-to-configuration test
    amber doma profile set system.time-zone Europe/Berlin
    timeout 60 grep --quiet --max-count=1 "the time zone doesn't change to Europe/Berlin" \
      <(journalctl --boot --follow --lines=all --output=cat)
    is "$(zone)" New_York

    echo "Back on the system without one, the last one that counted is there again."
    $system/bin/switch-to-configuration test
    is "$(zone)" Tokyo
    is "$(readlink -f /run/current-system)" "$system"
    touch /persistent/restarted
    sync
    systemctl --no-block reboot
  '';

  machine = nixosSystem [
    ../example.nix
    ../vm.nix
    {
      doma = {
        package = lib.mkForce package;
        # Only needed to work out another version.
        sources = lib.mkForce [ ];
      };
      nixpkgs.hostPlatform = pkgs.stdenv.hostPlatform.system;
      virtualisation.graphics = false;
      # Every real computer has it. NixOS only leaves it out of its virtual machines.
      services.timesyncd.enable = lib.mkForce true;
      specialisation.before.configuration = {
        disabledModules = [ ../modules/clock.nix ];
        time.timeZone = "America/New_York";
      };

      # The script says when somebody signs in, and then it is amber, without a password.
      systemd.services.greetd.wantedBy = lib.mkForce [ ];
      services.greetd.settings.initial_session = {
        user = "amber";
        command = "${package}/bin/doma-session-manager";
      };
      systemd.services.inside = {
        wantedBy = [ "multi-user.target" ];
        after = [
          "dbus.service"
          "systemd-timesyncd.service"
        ];
        restartIfChanged = false;
        path = [
          package
          pkgs.glib
          pkgs.inotify-tools
          pkgs.util-linux
        ];
        serviceConfig.StandardOutput = "journal+console";
        script = inside;
      };
    }
  ];
in
pkgs.runCommand "doma-clock" { requiredSystemFeatures = [ "kvm" ]; } ''
  export TMPDIR=$PWD USE_TMPDIR=1
  timeout 600 ${lib.getExe machine.config.system.build.vm} < /dev/null
  if [ ! -e xchg/good ]; then
    grep -v 'kernel:\|audit' xchg/journal | tail -n 60
    exit 1
  fi
  touch $out
''
