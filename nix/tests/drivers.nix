# A printer that needs a driver, on a computer that builds and switches by itself (`crates/machines/src/tests/drivers.rs`). The
# printer is a port that only listens, and everything else is real: the driver, the version with it, and CUPS.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-drivers";
  test = "drivers";
  nodes.machine = import ./lib/installed.nix {
    inherit inputs pkgs desktop;
    # On the disk already, in place of a package cache.
    apps = [ "brlaser" ];
    settings.services.printing = true;
    more.system.extraDependencies = [ pkgs.socat ];
  };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      listener = "${pkgs.socat}/bin/socat";
    };
}
