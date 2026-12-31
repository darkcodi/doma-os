# Only reuse the installed firmware program when its source, artwork, build script,
# toolchain and dependencies still agree. The server never supplies a firmware program.
let
  tree =
    directory:
    let
      entries = builtins.readDir directory;
    in
    builtins.mapAttrs (
      name: kind:
      let
        path = directory + "/${name}";
      in
      if kind == "directory" then
        tree path
      else if kind == "regular" then
        builtins.hashFile "sha256" path
      else
        throw "Unexpected link in the boot menu sources."
    ) entries;
  file = path: builtins.hashFile "sha256" path;
in
builtins.hashString "sha256" (
  builtins.toJSON {
    menu = tree ../../crates/boot-menu;
    splash = tree ../../crates/splash;
    artwork = tree ../../crates/look/assets;
    cargo = import ./boot-cargo.nix ../..;
    config = if builtins.pathExists ../../.cargo then tree ../../.cargo else { };
    rust = file ../../rust-toolchain.toml;
  }
)
