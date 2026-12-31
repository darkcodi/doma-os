# Exercise a local candidate, with every referenced archive in the same folder as programs.json.
# tests/queue.sh nix build --offline --no-link --impure --file nix/checks/local-archives.nix --argstr directory /absolute/path
# Seed only the content-addressed inputs. The system uses the production URLs and store paths.
{ directory }:
let
  tree = builtins.getFlake (toString ../..);
  inputs = tree.inputs // {
    self = tree;
  };
  inherit (inputs.nixpkgs) lib;
  files = /. + directory;
  archives = files + "/programs.json";
  manifest = import ../archives/manifest.nix { inherit lib; } (lib.importJSON archives);
  original = builtins.getFlake "git+file://${toString ../..}?rev=${manifest.base}";
  # getFlake can leave this tree in the Git cache. Make the fixed-output source
  # that fetchTarball looks for available in the store before evaluating the patch.
  source = builtins.path {
    name = "source";
    path = original.outPath;
    sha256 = manifest.baseNarHash;
  };
  local = lib.mapAttrsToList (
    _: item:
    toString (
      builtins.path {
        name = item.archive;
        path = files + "/${item.archive}";
        recursive = false;
        inherit (item) sha256;
      }
    )
  ) manifest.programs;
  candidate = import ../. { inherit inputs archives; };
  baseline = import ../tests/lib/released.nix { release = original; };
  patch = import ../tests/lib/released.nix {
    release = tree;
    manifestFile = archives;
  };
  inherit ((candidate.lib.fromFolder ./folders/amber).nixosConfigurations.doma.config.doma)
    package
    finished
    ;
  expected = builtins.unsafeDiscardStringContext package.archiveBase.outPath;
in
assert original.narHash == manifest.baseNarHash;
assert builtins.pathExists source;
assert baseline.version == package.archiveBase.version;
assert patch.version == manifest.version;
assert patch.doma.archiveBase.name == "doma-${baseline.version}";
assert lib.attrNames patch.doma.replacements == lib.attrNames manifest.programs;
assert map toString local == map (item: item.path) finished.archives;
assert finished.needs != [ ] && (builtins.head finished.needs).path == expected;
assert lib.all (need: finished.programs ? ${need.path}) finished.needs;
assert package.outPath == candidate.packages.${manifest.system}.doma.outPath;
package
