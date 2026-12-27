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
  # What can't be worked out can't be installed either.
  tried =
    otherwise: value:
    let
      result = builtins.tryEval (builtins.deepSeq value value);
    in
    if result.success then result.value else otherwise;
in
{
  # Second names of packages. The list that nixpkgs publishes has only the first one.
  others =
    let
      isListed = lib.genAttrs listed (_: true);
    in
    lib.filter (name: !(isListed ? ${name}) && tried false (lib.isDerivation pkgs.${name})) (
      lib.attrNames pkgs
    );

  paths = lib.genAttrs (lib.sublist (lib.toInt from) (lib.toInt count) listed) (
    name:
    let
      package = lib.attrByPath (lib.splitString "." name) null pkgs;
    in
    tried [ ] (
      lib.optionals (lib.isDerivation package) (
        map (output: builtins.unsafeDiscardStringContext package.${output}.outPath) (
          package.meta.outputsToInstall or [ "out" ]
        )
      )
    )
  );
}
