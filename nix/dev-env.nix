# The same on the build server and in a development shell.
{ pkgs }:
{
  # What the compositor opens by its name at run time, and the password checker of the lock screen.
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
    pkgs.libglvnd
    pkgs.libgbm
    pkgs.pam
    pkgs.wayland
  ];
}
