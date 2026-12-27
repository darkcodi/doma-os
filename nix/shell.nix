# Every tool for working on Doma, in the versions of flake.lock.
{ pkgs, build }:
pkgs.mkShell {
  name = "doma";

  # The libraries and the toolchain that the package is built with.
  inputsFrom = [ build.releaseDeps ];

  packages =
    (with build.rust; [
      cargo
      clippy
      rustc
      rustfmt
    ])
    ++ (with pkgs; [
      rust-analyzer

      # Only some tests start these. What all of them need is below.
      qemu_kvm
      weston
      xwayland-satellite

      # Looking at what happens on a screen.
      wayland-utils

      # This folder, and `nix/programs.sh` in it.
      brotli
      curl
      gh
      nixfmt
      openssl
      zstd
    ])
    ++ build.testTools;

  env = {
    # rust-analyzer and links into the standard library.
    RUST_SRC_PATH = "${build.rust.rustPlatform.rustLibSrc}";
    # What the compositor opens by its name at run time, and the password checker of the lock screen.
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
      pkgs.libglvnd
      pkgs.libgbm
      pkgs.pam
      pkgs.wayland
    ];
  };
}
