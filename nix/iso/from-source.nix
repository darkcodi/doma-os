# The offline image of the desktop in `folder`. Nix builds the live system and the one to install, and `doma-installer` adds the
# profile (crates/installer/src/image.rs). The result is a folder with `doma.iso`.
{
  inputs,
  pkgs,
  desktop,
  # A folder with the profile, and setup.json, which is the same after Doma has read it.
  folder,
  # What a test adds to the systems, and the build that brings the same to an installed one (`through` in ../lock.nix).
  modules ? [ ],
  through ? null,
}:
let
  inherit (pkgs) lib;

  live =
    (inputs.self.lib.fromFolderWith modules folder)
    .nixosConfigurations.installer.config.system.build.domaImage;

  lock = builtins.toFile "flake.lock" (
    import ../lock.nix {
      inherit lib;
      inherit (inputs) self;
      inherit through;
    }
  );
in
pkgs.runCommand "doma-image-from-source" { nativeBuildInputs = [ desktop ]; } ''
  export HOME=$PWD/home
  mkdir -p $HOME $out
  cp -r ${folder} profile
  chmod -R u+w profile
  cp ${lock} profile/flake.lock
  doma-installer --make-image profile ${live} $out/doma.iso
  (cd $out && sha256sum --check doma.iso.sha256)
''
