# Nix, at a distance (docs/PERFORMANCE.md, "The expensive neighbor").
{ config, lib, ... }:
{
  nix = {
    # Builds take what nobody else wants.
    daemonCPUSchedPolicy = "idle";
    daemonIOSchedClass = "idle";
    # NixOS trusts only root here, and that stays: whoever is trusted can become root by a build. The owner has `sudo`.
    settings = {
      experimental-features = [
        "nix-command"
        "flakes"
      ];
      # A build that fills the disk would take the desktop with it. Below 1 GiB, Nix first clears away what no version uses.
      min-free = 1024 * 1024 * 1024;
    };
    # Versions come from the lock file of the profile. A second place would only disagree with it.
    channel.enable = false;
  };

  # A priority only counts among neighbors, and next to the desktop are only a few slices. So all of Nix has one of its own.
  # The activation helper puts what it starts in there as well.
  systemd.slices.builds = {
    description = "Builds";
    sliceConfig = {
      CPUWeight = "idle";
      IOWeight = 1;
    };
  };
  systemd.services.nix-daemon.serviceConfig = {
    Slice = "builds.slice";
    # Beyond this, builds are slowed down before the desktop has to give anything away. Percent of the memory there is.
    MemoryHigh = "50%";
    # When memory runs out in spite of that, a build ends and not an app.
    OOMScoreAdjust = 500;
  };

  # Everything that is needed to work out the next version without a network.
  system.extraDependencies = config.doma.sources;

  # Manuals are on the web. The ones of NixOS would even describe files that don't exist here.
  documentation.enable = lib.mkDefault false;

  # The installer looks at the hardware itself. This one brings tools for a file system that Doma doesn't have.
  system.tools.nixos-generate-config.enable = lib.mkDefault false;
}
