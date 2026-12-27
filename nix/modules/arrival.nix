# The menu before the start names versions, and many of them can share one system. So whoever has chosen one there finds its
# settings and its apps as well: this goes to that version, as History does, before anybody can sign in
# (`services/profile-service`, docs/ARCHITECTURE.md).
#
# The computer gets to its greeter whatever happens in here. Nothing requires this unit, and a failure is only a line in the
# journal. If it hangs, it has 20 seconds, and 5 more for each way of ending it.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) owner package;
in
{
  systemd.services.doma-arrival = lib.mkIf (!config.doma.apps.fixed) {
    description = "Goes to the version that was chosen before the start";
    wantedBy = [ "multi-user.target" ];
    # The profile is in a kept folder.
    after = [ "doma-folders-boot.service" ];
    before = [
      "greetd.service"
      "systemd-user-sessions.service"
    ];
    # It is about the start of the computer, and that is over.
    restartIfChanged = false;
    path = [ pkgs.git ];
    environment.HOME = config.users.users.${owner}.home;
    serviceConfig = {
      Type = "oneshot";
      RemainAfterExit = true;
      User = owner;
      ExecStart = "-${package}/bin/doma-profile-service arrive";
      TimeoutStartSec = 20;
      TimeoutStopSec = 5;
    };
  };
}
