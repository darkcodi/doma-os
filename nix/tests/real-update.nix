# From the last release of Doma to this source and back, while windows are open (`crates/machines/src/tests/real_update.rs`).
#
# The computer starts with the release and the very programs that people have. GitHub, on the computer itself, offers this
# source as the next one, and Doma Update of the release does the rest. Its firmware begins with the menu of the release.
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  release = builtins.getFlake (import ../released.nix);
  released = import ./lib/released.nix { inherit release; };
  # Only its name on the made-up GitHub. The programs say the version that they have.
  next = "99.0";

  # Keep the production inputs of a complete release. Only older test
  # desktops replace the programs of the source with a development build.
  complete =
    builtins.pathExists ../archives.json && (pkgs.lib.importJSON ../archives.json).format == 2;
  source = pkgs.runCommand "doma-next" { } ''
    cp -r --no-preserve=ownership ${inputs.self} $out
    chmod -R u+w $out
    ${pkgs.lib.optionalString (!complete) "rm -f $out/nix/programs.json $out/nix/archives.json"}
    substituteInPlace $out/flake.nix --replace-fail 'outputs = inputs: import ./nix { inherit inputs; };' '
      outputs = inputs:
        let doma = import ./nix { inherit inputs; };
        in doma // {
          lib = doma.lib // ((import ./nix/tests/lib/build-with-a-menu/flake.nix).outputs { doma = inputs.self; }).lib;
        };'
  '';
  internet = import ./lib/internet.nix {
    inherit inputs pkgs;
    doma = {
      inherit source;
      version = next;
    };
  };

  lockOf =
    self: more:
    import ../lock.nix (
      {
        inherit (pkgs) lib;
        inherit self;
      }
      // more
    );
in
{
  name = "doma-real-update";
  test = "real-update";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        (import ./lib/installed.nix {
          inherit inputs pkgs desktop;
          apps = [
            "foot"
            "xterm"
          ];
          installedApps = [
            "foot"
            "xterm"
          ];
          build = {
            flake = release;
            modules = released.modules ++ [ ./lib/with-a-menu.nix ];
            name = released.version;
            # Its versions are made through a folder of this source (`lib/build-as-released`).
            lock =
              let
                lock = builtins.fromJSON (lockOf release { through = "nix/tests/lib/build-as-released"; });
              in
              builtins.toJSON (
                lib.recursiveUpdate lock { nodes.doma.locked = { inherit (inputs.self) narHash; }; }
              );
          };
          next = {
            flake = inputs.self;
            modules = [
              (import ./lib/in-a-test.nix { inherit desktop; })
              ./lib/with-a-menu.nix
            ];
            name = next;
            lock = lockOf inputs.self { };
          };
          more = {
            imports = [ internet.module ];
            system.extraDependencies = [ inputs.self.outPath ];
          };
        })
      ];
      # Eight windows, and a version that is worked out behind them.
      virtualisation.memorySize = lib.mkOverride 40 5120;
    };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      old = released.version;
      new = next;
    };
}
