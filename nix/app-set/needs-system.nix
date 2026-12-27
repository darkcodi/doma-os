# Whether an app needs a part of the system, by its name in nixpkgs. `list` is `crates/profile/src/needs-system.txt`, which the
# profile service reads as well, or the copy of it that a system was made with.
{ lib, list }:
let
  names = lib.filter (line: line != "" && !lib.hasPrefix "#" line) (
    map lib.trim (lib.splitString "\n" (builtins.readFile list))
  );
  known = lib.genAttrs names (_: true);
in
name: known ? ${name}
