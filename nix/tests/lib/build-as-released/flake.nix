# The same as `build-with-a-menu`, for a computer with the last release of Doma (`../released.nix`). It comes from this source
# and not from that of the release, because the programs that people have take the place of those that Nix would compile.
{
  inputs = {
    doma.url = "flake:doma";
    nixpkgs.follows = "doma/nixpkgs";
  };

  outputs =
    { doma, ... }:
    {
      lib.fromFolder = doma.lib.fromFolderWith (
        (import ../released.nix { release = doma; }).modules ++ [ ../with-a-menu.nix ]
      );
    };
}
