# The boot menu and its build script use only this part of the workspace.
# Keep versions, sources and checksums. A new dependency of an unrelated
# app should not require rebuilding the firmware.
root:
let
  read = name: builtins.fromTOML (builtins.readFile (root + "/${name}"));
  manifest = read "Cargo.toml";
  lock = read "Cargo.lock";
  packages = builtins.groupBy (p: p.name) lock.package;
  locked =
    dependency:
    let
      parts = builtins.match "([^ ]+)( ([^ ]+)( .*)?)?" dependency;
      name = builtins.head parts;
      version = builtins.elemAt parts 2;
      fits = p: version == null || p.version == version;
      matches = builtins.filter fits packages.${name};
    in
    if matches == [ ] then
      throw "Missing boot menu dependency ${dependency}"
    else
      map (package: {
        key = builtins.toJSON [
          package.name
          package.version
          (package.source or null)
        ];
        inherit package;
      }) matches;
  closure = builtins.genericClosure {
    startSet = locked "doma-boot-menu";
    operator = { package, ... }: builtins.concatMap locked package.dependencies or [ ];
  };
  selected = map (entry: entry.package) closure;
  names = builtins.groupBy (p: p.name) selected;
  relevant = builtins.filter (
    name:
    let
      dependency = manifest.workspace.dependencies.${name};
    in
    builtins.hasAttr (dependency.package or name) names
  ) (builtins.attrNames manifest.workspace.dependencies);
in
{
  workspace =
    (builtins.removeAttrs manifest.workspace [
      "members"
      "dependencies"
    ])
    // {
      dependencies = builtins.intersectAttrs (builtins.groupBy (
        name: name
      ) relevant) manifest.workspace.dependencies;
    };
  inherit (manifest.profile) release;
  patch = manifest.patch or { };
  replace = manifest.replace or { };
  lock = lock // {
    package = selected;
  };
}
