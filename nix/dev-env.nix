# The same on the build server and in a development shell.
{ pkgs, build }:
{
  # rust-analyzer and links into the standard library.
  RUST_SRC_PATH = "${build.rust.rustPlatform.rustLibSrc}";
  # What the compositor opens by its name at run time, and the password checker of the lock screen.
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
    pkgs.libglvnd
    pkgs.libgbm
    pkgs.pam
    pkgs.wayland
  ];
}
