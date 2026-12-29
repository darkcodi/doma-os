# Requested only on a computer that accepts builds. Use the same pinned tools,
# native libraries and setup hooks as a development shell, without its desktop,
# virtual machines or Cargo launcher.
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
  build = import ./package.nix { inherit pkgs crane; };
in
pkgs.runCommandCC "doma-build-tools"
  {
    inherit (build.common) buildInputs;
    # An executable sent to a laptop should never look for the server's tools.
    NIX_NO_SELF_RPATH = 1;
    nativeBuildInputs =
      build.common.nativeBuildInputs
      ++ (with build.rust; [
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
    env = import ./dev-env.nix { inherit pkgs build; };
  }
  ''
    # Capture the setup hooks' search paths here. No shell startup files or
    # untrusted project files run in the account that starts the service.
    mkdir -p "$out/bin"
    {
      echo '#!${pkgs.runtimeShell}'
      for key in PATH AR CC CXX LD LIBCLANG_PATH BINDGEN_EXTRA_CLANG_ARGS RUST_SRC_PATH LD_LIBRARY_PATH \
          ''${!NIX_CFLAGS*} ''${!NIX_LDFLAGS*} ''${!NIX_CC*} ''${!NIX_BINTOOLS*} ''${!NIX_PKG_CONFIG*} ''${!PKG_CONFIG*}; do
        if [[ -v $key ]]; then printf 'export %s=%q\n' "$key" "''${!key}"; fi
      done
      echo 'export DOMA_BUILD_REAL_CARGO=${build.rust.cargo}/bin/cargo'
      echo 'export DOMA_BUILD_RUSTUP=${pkgs.rustup}/bin/rustup'
      echo 'export DOMA_BUILD_WILD=${pkgs.wild}/bin/ld.wild'
      echo 'exec "$@"'
    } > "$out/bin/doma-build-env"
    chmod +x "$out/bin/doma-build-env"
  ''
