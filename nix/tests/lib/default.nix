# What tests add to a machine: two small programs that fill a folder and look at it, and one that asks the desktop what it
# shows.
#
# `boots.py` and `hands.py` are their other half. A test script starts with them: `builtins.readFile ./lib/boots.py + "…"`.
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
    (program "ask-screen")
    (program "fill-folder")
    (program "look-at")
  ];
}
