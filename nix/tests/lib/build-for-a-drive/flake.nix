# The Doma build that `image.nix` names in the profile on a drive: this one, and what a test needs to look at the system that
# the installer makes with it. Like `../build`, for a computer whose disk isn't laid out yet.
{
  inputs = {
    doma.url = "flake:doma";
    nixpkgs.follows = "doma/nixpkgs";
  };

  outputs =
    { doma, ... }:
    {
      lib.fromFolder = doma.lib.fromFolderWith [
        (import "${doma}/nix/tests/lib/watched.nix" {
          desktop = doma.packages.x86_64-linux.doma-quick;
        })
      ];
    };
}
