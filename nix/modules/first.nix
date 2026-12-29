# Who goes first when there isn't enough for all (docs/ARCHITECTURE.md, "Who goes first"). The desktop has its weight and its memory
# from the session manager (services/session-manager/src/groups.rs), and apps have theirs from the watcher. This is what a
# session can't do by itself.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  sound = lib.optionals config.services.pipewire.enable [
    "pipewire"
    "pipewire-pulse"
    "wireplumber"
  ];
  ours = sound ++ [
    "doma-ask"
    "doma-confirm"
    "doma-notifications"
    "doma-portal"
  ];
in
{
  # The desktop has parts among the services of its owner, too, such as sound and balloons. They go before apps.
  systemd.user.slices.session.sliceConfig.CPUWeight = 1000;

  # The compositor may put its one thread for input and pictures before every ordinary program (compositor/src/on_time.rs). The
  # lowest priority of that kind is enough. The session manager keeps the right from all others, and what systemd starts for the
  # owner doesn't have it at all.
  #
  # It is a rule of its own, after all others. `limits` of this service would do nothing: greetd takes over the rules of `login`,
  # and there it would be for every console, too.
  security.pam.services.greetd.rules.session.doma-on-time = {
    order = 20000;
    # Whoever doesn't get it signs in nevertheless.
    control = "optional";
    modulePath = "${pkgs.linux-pam}/lib/security/pam_limits.so";
    settings.conf = toString (
      pkgs.writeText "doma-on-time.conf" ''
        ${config.doma.owner} - rtprio 1
      ''
    );
  };

  systemd.user.services = lib.mkMerge [
    # Sound never waits for memory that was compressed.
    (lib.genAttrs sound (_: {
      serviceConfig.MemorySwapMax = 0;
    }))
    # When memory runs out, an app ends, and none of these. systemd gives its services 200, no less than 100 is allowed here, and
    # an app has 300 (services/session-manager/src/process.rs).
    (lib.genAttrs ours (_: {
      serviceConfig.OOMScoreAdjust = 100;
    }))
  ];
}
