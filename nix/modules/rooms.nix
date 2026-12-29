# What `doma-room` needs to run an app in a room of its own (docs/APP_ISOLATION_DESIGN.md). Nothing of it runs as root.
{ config, pkgs, ... }:
{
  # A room has a network of its own, and the owner's folders in there are shown by a program. Both are asked for by somebody without
  # rights, who can't load anything.
  boot.kernelModules = [
    "tun"
    "fuse"
  ];

  # `doma-room` takes these from `/run/current-system/doma/room-tools/bin`, and never from the owner's PATH, in which anything can be.
  doma.recorded.room-tools = pkgs.buildEnv {
    name = "doma-room-tools";
    paths = [
      pkgs.bubblewrap
      pkgs.xdg-dbus-proxy
      # Older apps only know X. Each of them gets a server of its own.
      pkgs.xwayland-satellite
      # `pipewire-pulse`, of the same version as the server that it talks to.
      config.services.pipewire.package
    ];
    pathsToLink = [ "/bin" ];
  };
}
