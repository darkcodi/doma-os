# Each commit is a line of the menu before the start (`crates/machines/src/tests/commits.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
{
  name = "doma-commits";
  test = "commits";
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        apps = [
          "foot"
          "tailscale"
        ];
        # The versions that are made on it have the menu, too.
        build = {
          flake = inputs.self;
          modules = [ (import ./lib/in-a-test.nix { inherit desktop; }) ];
          lock = import ../lock.nix {
            inherit (inputs.nixpkgs) lib;
            inherit (inputs) self;
            through = "nix/tests/lib/build-with-a-menu";
          };
          name = "1.0";
        };
        modules = [ ./lib/with-a-menu.nix ];
      })
    ];
    # A cable that nobody answers on keeps NetworkManager busy for minutes, and Tailscale waits for the network.
    virtualisation.vlans = [ ];
  };
}
