# For `needs-system.sh`: where the packages of nixpkgs are in the store, by their names. Nothing is built or written.
{
  # The source of nixpkgs, and a file with names in it, as a JSON list.
  nixpkgs,
  names,
  # Which part of the list. All of it at once would take tens of gigabytes of memory.
  from ? "0",
  count ? "2500",
}:
let
  pkgs = import nixpkgs {
    localSystem = "x86_64-linux";
    config.allowUnfree = true;
    config.allowInsecurePredicate = _: true;
    overlays = [ ];
  };
  inherit (pkgs) lib;
  listed = builtins.fromJSON (builtins.readFile names);
  at = name: lib.attrByPath (lib.splitString "." name) null pkgs;
  # What can't be worked out can't be installed either.
  tried =
    otherwise: value:
    let
      result = builtins.tryEval (builtins.deepSeq value value);
    in
    if result.success then result.value else otherwise;

  # Groups whose packages are at the top level by now. nixpkgs keeps the old names, such as `xfce.thunar`, and many guides
  # have them.
  moved = [
    "lomiri"
    "mate"
    "pantheon"
    "xfce"
    "xorg"
  ];

  # Everything that `buildEnv` takes from a package. Some bring others along: KDE Partition Manager does nothing without a
  # service that is in `kpmcore`.
  outputsOf =
    package:
    map (output: builtins.unsafeDiscardStringContext package.${output}.outPath) (
      package.meta.outputsToInstall or [ "out" ]
    )
    ++ lib.concatMap outputsOf (lib.filter lib.isDerivation (package.propagatedUserEnvPkgs or [ ]));
in
{
  # Second names of packages. The list that nixpkgs publishes has only the first one.
  others =
    let
      isListed = lib.genAttrs listed (_: true);
      inside = group: map (name: "${group}.${name}") (lib.attrNames (pkgs.${group} or { }));
    in
    lib.filter (name: !(isListed ? ${name}) && tried false (lib.isDerivation (at name))) (
      lib.attrNames pkgs ++ lib.concatMap inside moved
    );

  paths = lib.genAttrs (lib.sublist (lib.toInt from) (lib.toInt count) listed) (
    name: tried [ ] (lib.optionals (lib.isDerivation (at name)) (outputsOf (at name)))
  );
}
