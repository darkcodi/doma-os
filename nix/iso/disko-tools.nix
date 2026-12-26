# disko writes the script for a disk on the spot, because only then is the disk known. These are what it needs for that
# without a network. Any layout of the same shape has them, so this one has names that no disk has.
{ lib, pkgs }:
{
  source,
  program,
  packages,
}:
let
  layout = (import ../disk.nix { inherit lib; }).layout;
  script =
    encrypted:
    (import source { inherit lib; })._cliDestroyFormatMount {
      disko.devices = layout {
        device = "/dev/sample";
        inherit encrypted;
        passphrase = "/run/sample";
      };
    } (import packages { inherit (pkgs.stdenv.hostPlatform) system; });
in
[
  program
  (script true)
  (script false)
  (script true).inputDerivation
  pkgs.stdenvNoCC
  pkgs.makeWrapper
  pkgs.shellcheck-minimal
]
