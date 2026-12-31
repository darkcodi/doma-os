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

  env = import ./dev-env.nix { inherit pkgs; } // {
    # rust-analyzer and links into the standard library.
    RUST_SRC_PATH = "${build.rust.rustPlatform.rustLibSrc}";
  };

  # Nix puts its own Cargo before the one in the session. Keep the installed
  # launcher first, with the Cargo of this shell right behind it.
  shellHook = ''
    if [ -x /run/current-system/doma/cargo/bin/cargo ]; then
      export PATH="/run/current-system/doma/cargo/bin:$PATH"
    fi
  '';
}
