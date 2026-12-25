# What tests of kept folders add to a machine: two small programs that fill a folder and look at it.
#
# `boots.py` is their other half. A test script starts with it: `builtins.readFile ./lib/boots.py + "…"`.
{ pkgs, ... }:
let
  program =
    name:
    pkgs.writeScriptBin name (
      "#!${pkgs.python3Minimal}/bin/python3 -I\n" + builtins.readFile (./. + "/${name}.py")
    );
in
{
  environment.systemPackages = [
    (program "fill-folder")
    (program "look-at")
  ];
}
