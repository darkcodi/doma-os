# Who goes first when there isn't enough for all (docs/ARCHITECTURE.md, "Who goes first"). The desktop has its weight and its memory
# from the session manager (services/session-manager/src/groups.rs), and apps have theirs from the watcher. This is what a
# session can't do by itself.
{ config, lib, ... }:
{
  # The desktop has parts among the services of its owner, too, such as sound and balloons. They go before apps.
  systemd.user.slices.session.sliceConfig.CPUWeight = 1000;

  # Sound never waits for memory that was compressed.
  systemd.user.services = lib.mkIf config.services.pipewire.enable (
    lib.genAttrs [ "pipewire" "pipewire-pulse" "wireplumber" ] (_: {
      serviceConfig.MemorySwapMax = 0;
    })
  );
}
