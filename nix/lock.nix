# The `flake.lock` for a system that is made with this very build: every version it uses, each pinned. The first profile on a
# computer starts with it (`<system>/doma/flake.lock`), so the next version can be worked out at once and without a network.
#
# `services/activation-helper/src/flake.rs` makes the same step from the lock file of a build to one for a system, for
# builds that come along as source.
{
  lib,
  self,
  # A folder of this build with a flake of its own, which uses this one and its nixpkgs. Then it is what the system is made
  # with.
  through ? null,
}:
let
  own = lib.importJSON (self.outPath + "/flake.lock");

  # An input that follows another one says so with a path from the root, and this build is below the root now.
  steps = [ "doma" ] ++ lib.optional (through != null) "doma";
  below = path: if lib.isList path then steps ++ path else path;
  nodes = lib.mapAttrs (
    _: node:
    node
    // lib.optionalAttrs (node ? inputs) { inputs = lib.mapAttrs (_: below) node.inputs; }
    // lib.optionalAttrs (node ? parent) { parent = below node.parent; }
  ) (removeAttrs own.nodes [ own.root ]);

  # Nix looks for the content in its store first, and the source of the running build is always there. Only another computer
  # needs the address. Edits that aren't committed aren't at that address. There, Nix finds other content than the hash
  # says, and stops.
  locked = {
    inherit (self) narHash;
    lastModified = self.lastModified or 1;
    type = "github";
    owner = "darkcodi";
    repo = "doma-os";
    rev =
      self.rev
        or (lib.removeSuffix "-dirty" (self.dirtyRev or (lib.concatStrings (lib.replicate 40 "0"))));
  };
  # What the flake of a system calls the build.
  original = {
    id = "doma";
    type = "indirect";
  };

  build = {
    inputs = lib.mapAttrs (_: below) own.nodes.${own.root}.inputs;
    inherit locked original;
  };
in
builtins.toJSON {
  version = 7;
  root = "root";
  nodes =
    nodes
    // {
      root.inputs.doma = "doma";
    }
    // (
      if through == null then
        { doma = build; }
      else
        {
          doma = {
            inputs = {
              doma = "doma_itself";
              nixpkgs = [
                "doma"
                "doma"
                "nixpkgs"
              ];
            };
            locked = locked // {
              dir = through;
            };
            inherit original;
          };
          doma_itself = build;
        }
    );
}
