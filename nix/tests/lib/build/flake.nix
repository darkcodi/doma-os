# The Doma build that `installed.nix` puts on a computer: this one, and what a test needs to look at the system it leads to.
# Versions that are made on that computer have to be made with it as well, or a switch would take the test's hands away.
{
  inputs = {
    doma.url = "flake:doma";
    # An update moves the nixpkgs of the build that a profile names, so this has to be one like any other.
    nixpkgs.follows = "doma/nixpkgs";
  };

  outputs =
    { doma, ... }:
    {
      lib.fromFolder = doma.lib.fromFolderWith [
        (import "${doma}/nix/tests/lib/in-a-test.nix" { desktop = doma.packages.x86_64-linux.doma-quick; })
      ];
    };
}
