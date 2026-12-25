# Every tool for working on Doma, in the versions of flake.lock.
{ pkgs, build }:
pkgs.mkShell {
  name = "doma";

  # The libraries and the toolchain that the package is built with.
  inputsFrom = [ build.doma.unwrapped ];

  packages =
    (with build.rust; [
      cargo
      clippy
      rustc
      rustfmt
    ])
    ++ (with pkgs; [
      cargo-nextest
      rust-analyzer

      # Tests start programs of their own, and so do the scripts beside them.
      btrfs-progs
      bubblewrap
      dbus
      git
      jq
      openssh
      qemu_kvm
      weston
      xwayland-satellite

      # Looking at what happens on a screen.
      wayland-utils

      # This folder.
      nixfmt
    ]);

  env = {
    # rust-analyzer and links into the standard library.
    RUST_SRC_PATH = "${build.rust.rustPlatform.rustLibSrc}";
    # What the compositor opens by its name at run time.
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath [
      pkgs.libglvnd
      pkgs.libgbm
      pkgs.wayland
    ];
  };
}
