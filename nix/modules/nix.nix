# Nix, at a distance (docs/PERFORMANCE.md, "The expensive neighbor").
{ config, lib, ... }:
let
  # Finished programs of Doma (nix/programs.sh), those of its releases and those of the branch main. Nobody signs them,
  # because whoever can change them can change the source of this system as well.
  #
  # The priority makes them the last place to look, after cache.nixos.org with its 40. So GitHub only has to answer for what
  # that one doesn't have, and can't bring another program under the name of one that it does have.
  #
  # `services/activation-helper/src/programs.rs` has the same addresses, for the repository of a fork.
  programs =
    map
      (
        entry:
        "https://github.com/${import ../repository.nix}/releases/download/${entry}?trusted=1&priority=50"
      )
      [
        "programs-releases"
        "programs-main"
      ];
in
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
      substituters = programs;
      # Nix tries everything five times. So a place that nobody reaches costs half a minute, and one that falls silent two
      # and a half. It would be 25.
      connect-timeout = 5;
      stalled-download-timeout = 30;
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

  # Keep both the sources for offline evaluation and the whole checked base. A replaced
  # executable loses its link in bin, but the next patch will verify the same base again.
  system.extraDependencies =
    config.doma.sources
    ++ lib.optional (config.doma.package ? archiveBase) config.doma.package.archiveBase;

  # Manuals are on the web. The ones of NixOS would even describe files that don't exist here.
  documentation.enable = lib.mkDefault false;

  # The installer looks at the hardware itself. This one brings tools for a file system that Doma doesn't have.
  system.tools.nixos-generate-config.enable = lib.mkDefault false;
}
