# `doma-catalog` alone. It needs few of the workspace's dependencies, and none of its other crates but the profile library,
# so a change somewhere else in Doma neither compiles it nor makes the catalog again.
{ lib, rustPlatform }:
let
  root = ../..;
  files = lib.fileset;
  manifests = folder: files.fileFilter (file: file.name == "Cargo.toml") folder;
  folders =
    parent: map (name: "${parent}/${name}") (lib.attrNames (builtins.readDir (root + "/${parent}")));
  members = lib.filter (folder: builtins.pathExists (root + "/${folder}/Cargo.toml")) (
    [
      "cli"
      "compositor"
    ]
    ++ lib.concatMap folders [
      "apps"
      "crates"
      "services"
    ]
  );
  # What the build is about.
  real = [
    "crates/profile"
    "crates/updates"
  ];

  # Where Cargo expects the sources of a member.
  sourcesOf =
    folder:
    let
      manifest = lib.importTOML (root + "/${folder}/Cargo.toml");
      places = kind: usual: map (target: target.path or (usual target.name)) (manifest.${kind} or [ ]);
    in
    map (file: "${folder}/${file}") (
      [
        "src/lib.rs"
        "src/main.rs"
      ]
      ++ places "bin" (
        name: if name == manifest.package.name then "src/main.rs" else "src/bin/${name}.rs"
      )
      ++ places "example" (name: "examples/${name}.rs")
      ++ places "test" (name: "tests/${name}.rs")
      ++ places "bench" (name: "benches/${name}.rs")
    );
in
rustPlatform.buildRustPackage {
  pname = "doma-catalog";
  version = (lib.importTOML (root + "/Cargo.toml")).workspace.package.version;

  src = files.toSource {
    inherit root;
    fileset = files.unions [
      (root + "/Cargo.toml")
      (root + "/Cargo.lock")
      # Cargo wants to see all members of the workspace.
      (manifests (root + "/apps"))
      (manifests (root + "/cli"))
      (manifests (root + "/compositor"))
      (manifests (root + "/crates"))
      (manifests (root + "/services"))
      (root + "/crates/profile/src")
      (files.difference (root + "/crates/updates") (root + "/crates/updates/tests"))
    ];
  };

  cargoLock = {
    lockFile = root + "/Cargo.lock";
    # Nothing here uses them. But they are in the lock file, and Nix wants to know every download.
    outputHashes = {
      "alacritty_terminal-0.26.1-dev" = "sha256-mE/BQTku6Em4cT046VcPsDs8QvoY9eygBD5lxhCDLPw=";
      "smithay-0.7.0" = "sha256-r05waY/EGFVaO0FqpAT/jG3G5wmS128uG9dH94JM+uo=";
    };
  };

  # The others get empty sources.
  postPatch = ''
    for file in ${lib.escapeShellArgs (lib.concatMap sourcesOf (lib.subtractLists real members))}; do
      mkdir -p "$(dirname "$file")"
      [ -e "$file" ] || echo 'fn main() {}' > "$file"
    done
  '';

  cargoBuildFlags = [
    "--package=doma-updates"
    "--bin=doma-catalog"
    "--no-default-features"
    "--features=make"
  ];
  # The tests of the workspace cover it.
  doCheck = false;

  meta = {
    description = "Makes the app catalog of Doma OS";
    license = lib.licenses.mit;
    mainProgram = "doma-catalog";
  };
}
