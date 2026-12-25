# A small computer with one account, `amber`. Tests start it, and so does `nix run .#vm`.
{ lib, ... }:
{
  doma = {
    setup = lib.importJSON ./checks/setup.json;
    computer = "vm";
    files = name: throw "The example has no file named ${name}.";
    recorded."setup.json" = ./checks/setup.json;
    # A machine in a machine would show nothing new.
    previews = lib.mkDefault false;
  };
  system.stateVersion = "26.11";
}
