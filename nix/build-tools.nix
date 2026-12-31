# Requested only on a computer that accepts builds. Use the same pinned
# native libraries and setup hooks as a development shell, without its desktop,
# virtual machines or Cargo launcher. `nix/build-tools.sh` checks before a push
# that every part comes finished, so no computer compiles one of them.
{
  nixpkgs,
  crane,
  system,
}:
let
  pkgs = import nixpkgs {
    inherit system;
    config = { };
    overlays = [ ];
  };
  inherit (pkgs) lib;
  build = import ./package.nix { inherit pkgs crane; };

  # cache.nixos.org has clippy and rustfmt only for the Rust that a nixpkgs uses for its own packages. In the stable one of
  # flake.lock that is an older Rust. In this commit of nixos-unstable it is the version of rust-toolchain.toml. All four
  # programs come from here, because clippy works only with the very compiler that it was built with. See docs/DEVELOPMENT.md,
  # "When Rust moves".
  recent = fetchTarball {
    name = "source";
    url = "https://github.com/NixOS/nixpkgs/archive/0a961f2ba865a8881a7689536f72d7a37a9b0c9b.tar.gz";
    sha256 = "sha256-cFFBlN1oB3vUYCTO5xXnLITRXejvLt/Nu7qx63hJFRs=";
  };
  recentPkgs = import recent {
    inherit system;
    config = { };
    overlays = [ ];
  };
  rust = recentPkgs.rustPackages;
  wanted = (lib.importTOML ../rust-toolchain.toml).toolchain.channel;
  glibc = from: lib.versions.majorMinor from.glibc.version;
in
assert lib.assertMsg (
  rust.rustc.version == wanted
) "nix/build-tools.nix has Rust ${rust.rustc.version}, and rust-toolchain.toml wants ${wanted}.";
# The compiler loads macros, which are linked with the glibc of flake.lock. A compiler with an older one can't.
assert lib.assertMsg (lib.versionAtLeast (glibc recentPkgs) (
  glibc pkgs
)) "nix/build-tools.nix has a compiler with an older glibc than flake.lock.";
pkgs.runCommandCC "doma-build-tools"
  {
    inherit (build.common) buildInputs;
    # An executable sent to a laptop should never look for the server's tools.
    NIX_NO_SELF_RPATH = 1;
    nativeBuildInputs =
      build.common.nativeBuildInputs
      ++ (with rust; [
        cargo
        rustc
        clippy
        rustfmt
      ])
      ++ build.testTools
      ++ (with pkgs; [
        sccache
        mold
      ]);
    env = import ./dev-env.nix { inherit pkgs; };
  }
  ''
    # Capture the setup hooks' search paths here. No shell startup files or
    # untrusted project files run in the account that starts the service.
    mkdir -p "$out/bin"
    {
      echo '#!${pkgs.runtimeShell}'
      for key in PATH AR CC CXX LD LIBCLANG_PATH BINDGEN_EXTRA_CLANG_ARGS LD_LIBRARY_PATH \
          ''${!NIX_CFLAGS*} ''${!NIX_LDFLAGS*} ''${!NIX_CC*} ''${!NIX_BINTOOLS*} ''${!NIX_PKG_CONFIG*} ''${!PKG_CONFIG*}; do
        if [[ -v $key ]]; then printf 'export %s=%q\n' "$key" "''${!key}"; fi
      done
      echo 'export DOMA_BUILD_REAL_CARGO=${rust.cargo}/bin/cargo'
      echo 'export DOMA_BUILD_RUSTUP=${pkgs.rustup}/bin/rustup'
      echo 'export DOMA_BUILD_WILD=${pkgs.wild}/bin/ld.wild'
      echo 'exec "$@"'
    } > "$out/bin/doma-build-env"
    chmod +x "$out/bin/doma-build-env"
    # The service works these tools out at each start, also without a network.
    ln -s ${recent} "$out/nixpkgs"
  ''
