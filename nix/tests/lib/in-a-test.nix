# A computer in a test (`watched.nix`) whose disk was finished before the test begins.
{ desktop }:
{ lib, ... }:
{
  imports = [
    ../../image.nix
    (import ./watched.nix { inherit desktop; })
  ];
  boot.loader.timeout = lib.mkForce 1;
}
