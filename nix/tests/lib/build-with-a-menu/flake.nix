# The same as in `../build`, for a computer whose firmware begins with Doma's menu, and on which Bluetooth breaks the greeter.
{
  inputs = {
    doma.url = "flake:doma";
    nixpkgs.follows = "doma/nixpkgs";
  };

  outputs =
    { doma, ... }:
    {
      lib.fromFolder = doma.lib.fromFolderWith [
        (import "${doma}/nix/tests/lib/in-a-test.nix" { desktop = doma.packages.x86_64-linux.doma-quick; })
        "${doma}/nix/tests/lib/with-a-menu.nix"
      ];
    };
}
