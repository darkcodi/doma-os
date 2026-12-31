# From the last release of Doma to this source and back, while windows are open (`crates/machines/src/tests/real_update.rs`).
#
# The computer starts with the release and the very programs that people have. This source is on its disk, as a system that is
# finished: working it out and building it would take minutes.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  release = builtins.getFlake (import ../released.nix);
  released = import ./lib/released.nix { inherit release; };
  lockOf =
    self:
    import ../lock.nix {
      inherit (pkgs) lib;
      inherit self;
    };
in
{
  name = "doma-real-update";
  test = "real-update";
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        builds = false;
        installedApps = [ "foot" ];
        build = {
          flake = release;
          inherit (released) modules;
          name = released.version;
          lock = lockOf release;
        };
        next = {
          flake = inputs.self;
          modules = [ (import ./lib/in-a-test.nix { inherit desktop; }) ];
          # Only its name in the profile. The programs say the version that they have.
          name = "99.0";
          lock = lockOf inputs.self;
        };
      })
    ];
    virtualisation.vlans = [ ];
  };
  facts =
    { nodes }:
    {
      old = nodes.machine.system.build.installed;
      new = nodes.machine.system.build.versions.next;
    };
}
