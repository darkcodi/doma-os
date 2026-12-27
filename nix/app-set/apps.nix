# Finds the apps of a profile in nixpkgs. A name that isn't there gets a sentence and not a trace.
{ lib }:
let
  quoted = builtins.toJSON;

  # What a name in `software.apps` stands for: `{ package }`, or `{ problem }` with the sentence for the owner.
  lookUp =
    pkgs: name:
    let
      parts = lib.splitString "." name;
      last = lib.last parts;
      group = lib.init parts;
      found = lib.attrByPath parts null pkgs;
    in
    # nixpkgs explains itself when a package was renamed or removed. That text goes to the owner as it is.
    if found == null then
      {
        problem =
          "software.apps: nixpkgs has no package named ${quoted name}."
          +
            lib.optionalString (similar pkgs group last != null)
              " Did you mean ${quoted (lib.concatStringsSep "." (group ++ [ (similar pkgs group last) ]))}?";
      }
    else if lib.isDerivation found then
      { package = found; }
    else if lib.isAttrs found && !(found ? __functor) then
      {
        problem = "software.apps: ${quoted name} is a group of packages in nixpkgs. Name one that is in it, as in ${quoted "${name}.name"}.";
      }
    else
      { problem = "software.apps: ${quoted name} is a part of nixpkgs, but not an app."; };

  # The package with the most similar name, or null. Only asked after a mistake, because it looks at every name.
  similar =
    pkgs: group: name:
    let
      around = lib.attrByPath group { } pkgs;
      # Two mistakes turn a name of three letters into nearly any other.
      most = if lib.stringLength name < 5 then 1 else 2;
      close = lib.filter (lib.strings.levenshteinAtMost most name) (
        if lib.isAttrs around then lib.attrNames around else [ ]
      );
      isPackage = other: (builtins.tryEval (lib.isDerivation around.${other})).value;
    in
    lib.findFirst isPackage null (
      lib.sort (a: b: lib.strings.levenshtein name a < lib.strings.levenshtein name b) close
    );
in
{
  inherit lookUp;

  findApp =
    pkgs: name:
    let
      result = lookUp pkgs name;
    in
    result.package or (throw result.problem);
}
