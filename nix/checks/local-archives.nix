# Exercise a local candidate, with every referenced archive in the same folder as programs.json.
# tests/queue.sh nix build --offline --no-link --impure --file nix/checks/local-archives.nix --argstr directory /absolute/path
# Seed only the content-addressed inputs. The system uses the production URLs and store paths.
{
  directory,
  # Keep all inputs and results in the store between authorized checks.
  keep ? false,
}:
let
  tree = builtins.getFlake (toString ../..);
  inputs = tree.inputs // {
    self = tree;
  };
  inherit (inputs.nixpkgs) lib;
  files = /. + directory;
  archives = files + "/programs.json";
  pin = lib.importJSON archives;
  complete = pin.format == 2;
  manifest = if complete then pin else import ../archives/manifest.nix { inherit lib; } pin;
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
    assert lib.assertMsg (
      builtins.hashFile "sha256" (files + "/${item.archive}") == item.sha256
    ) "Wrong SHA-256 for ${item.archive}";
    toString (
      builtins.path {
        name = item.archive;
        path = files + "/${item.archive}";
        recursive = false;
        inherit (item) sha256;
      }
    )
  ) manifest.programs;
  # Exercise the flake itself when the candidate is committed. Before that commit,
  # take the same Git snapshot and supply only the new manifest separately.
  stored = tree.outPath + "/nix";
  pinned = stored + "/archives.json";
  committed = builtins.pathExists pinned && builtins.readFile pinned == builtins.readFile archives;
  candidate = if committed then tree else import stored { inherit inputs archives; };
  baseline = import ../tests/lib/released.nix { release = original; };
  patch = import ../tests/lib/released.nix {
    release = tree;
    manifestFile = archives;
  };
  config =
    (candidate.lib.fromFolder (stored + "/checks/folders/amber")).nixosConfigurations.doma.config;
  inherit (config.doma) package finished;
  kept = map toString config.system.extraDependencies;
  expected = builtins.unsafeDiscardStringContext package.archiveBase.outPath;
  stage = name: builtins.trace "Checking ${name}";
  # The desktop alone doesn't retain the original archives or build-time
  # tools. Keep the exact fetchurl outputs alive, including Try on x.y.0.
  checked = inputs.nixpkgs.legacyPackages.${manifest.system}.linkFarm "doma-checked-archives" (
    [
      {
        name = "desktop";
        path = package;
      }
    ]
    ++ map (path: {
      name = "archives/${builtins.unsafeDiscardStringContext (baseNameOf path)}";
      inherit path;
    }) local
    ++ map (path: {
      name = "finished/${builtins.unsafeDiscardStringContext (baseNameOf (toString path))}";
      inherit path;
    }) config.doma.build.finished
    ++ lib.mapAttrsToList (name: path: {
      name = "programs/${name}";
      inherit path;
    }) config.doma.build.artifacts.binaries
  );
in
assert !keep || (complete && committed && !builtins.pathExists (stored + "/programs.json"));
if complete then
  assert stage "all Cargo binaries" (
    lib.attrNames manifest.programs == lib.attrNames config.doma.build.artifacts.binaries
  );
  assert stage "the local archives" (builtins.deepSeq local true);
  assert stage "the release version" (
    package.version == manifest.version && patch.version == manifest.version
  );
  assert stage "the update plan" (
    finished == null
    &&
      builtins.length config.doma.artifacts
      == builtins.length (lib.attrNames (removeAttrs manifest.programs [ "doma-try" ]))
    && lib.all (item: lib.elem item.path local) config.doma.artifacts
  );
  assert package.outPath == candidate.packages.${manifest.system}.doma.outPath;
  if keep then checked else package
else
  assert stage "the base commit" (original.narHash == manifest.baseNarHash);
  assert stage "the stored base source" (builtins.pathExists source);
  assert stage "the local archives" (builtins.deepSeq local true);
  assert stage "the checked package set" (baseline.version == package.archiveBase.version);
  assert stage "the release test" (patch.version == manifest.version);
  assert patch.doma.archiveBase.name == "doma-${baseline.version}";
  assert lib.attrNames patch.doma.replacements == lib.attrNames manifest.programs;
  assert stage "the update plan" (local == map (item: item.path) finished.archives);
  assert finished.needs != [ ] && (builtins.head finished.needs).path == expected;
  assert lib.all (need: finished.programs ? ${need.path}) finished.needs;
  assert package.outPath == candidate.packages.${manifest.system}.doma.outPath;
  assert stage "the installed system references" (
    lib.elem expected kept && lib.elem (toString source) kept
  );
  package
