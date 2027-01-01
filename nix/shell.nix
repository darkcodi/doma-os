# Every tool for working on Doma, in the versions of flake.lock.
{ pkgs, build }:
let
  # A newly downloaded gh can start before the guard gets the news from Nix.
  # Only the program's path goes to the guard. An older system doesn't know the
  # question, so always let gh run with whatever access the kernel gives it.
  withGuard = pkgs.writeShellScriptBin "gh" ''
    program=${pkgs.gh}/bin/gh
    if [ -x ${pkgs.gh}/bin/.gh-wrapped ]; then program=${pkgs.gh}/bin/.gh-wrapped; fi
    /run/current-system/sw/bin/busctl --system --auto-start=no --timeout=6s --quiet \
      call os.doma.Guard /os/doma/Guard os.doma.GuardFiles1 WaitForGh s "$program" \
      </dev/null 2>/dev/null || :
    exec ${pkgs.gh}/bin/gh "$@"
  '';
in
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
    if [ -x /run/current-system/sw/bin/doma-guard-service ]; then
      export PATH="${withGuard}/bin:$PATH"
    fi
    if [ -x /run/current-system/doma/cargo/bin/cargo ]; then
      export PATH="/run/current-system/doma/cargo/bin:$PATH"
    fi
  '';
}
