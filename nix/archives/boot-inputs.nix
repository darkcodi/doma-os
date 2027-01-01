# Only reuse the installed firmware program when its source, artwork, build script,
# toolchain and dependencies still agree. The server never supplies a firmware program.
# The source that is being installed evaluates this, for itself and for the system it makes.
root:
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
  file = name: builtins.hashFile "sha256" (root + "/${name}");
  # All that its build reads in crates/look/assets. A test in tools/programs/src/firmware.rs compares this with what it does.
  pictures = [
    "look.toml"
    "icons/64/doma.svg"
    "fonts/tahoma.ttf"
    "fonts/tahomabd.ttf"
  ];
  of =
    artwork:
    builtins.hashString "sha256" (
      builtins.toJSON {
        inherit artwork;
        menu = tree (root + "/crates/boot-menu");
        splash = tree (root + "/crates/splash");
        cargo = import ./boot-cargo.nix root;
        config = if builtins.pathExists (root + "/.cargo") then tree (root + "/.cargo") else { };
        rust = file "rust-toolchain.toml";
      }
    );
in
rec {
  # What a system records.
  fingerprint = of (
    builtins.listToAttrs (
      map (name: {
        inherit name;
        value = file "crates/look/assets/${name}";
      }) pictures
    )
  );
  # What systems up to 1 January 2027 have recorded, with every icon. It says more than is needed, so it is as good.
  before = of (tree (root + "/crates/look/assets"));
  matches = recorded: recorded == fingerprint || recorded == before;
}
