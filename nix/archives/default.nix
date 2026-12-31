# Optional patch of a published set of programs. The system and the modules still come
# from this source. The normal Folder builds and tests also keep using this source.
{
  current,
  pkgs,
  crane,
  listed,
  manifestFile,
}:
let
  inherit (pkgs) lib;
  manifest = import ./manifest.nix { inherit lib; } (lib.importJSON manifestFile);
  repository = "https://github.com/darkcodi/doma-os";
  source = fetchTarball {
    name = "source";
    url = "${repository}/archive/${manifest.base}.tar.gz";
    sha256 = manifest.baseNarHash;
  };
  checked = import ./compatible.nix {
    inherit current lib listed;
    inherit (manifest) programs;
    base = import "${source}/nix/package.nix" { inherit pkgs crane; };
    published = (lib.importJSON "${source}/nix/programs.json").${manifest.system} or null;
  };
  fetch =
    _: item:
    (pkgs.fetchurl {
      name = item.archive;
      url = "${repository}/releases/download/${item.bucket}/${item.archive}";
      inherit (item) sha256;
      curlOptsList = [
        "--max-filesize"
        (toString item.fileSize)
        "--proto"
        "=https"
      ];
    }).overrideAttrs
      {
        allowSubstitutes = false;
        preferLocalBuild = true;
      };
  doma = lib.makeOverridable (import ./assemble.nix) {
    inherit pkgs manifest manifestFile;
    base = checked.doma;
    archives = lib.mapAttrs fetch manifest.programs;
  };
in
if (lib.importJSON manifestFile).format or null == 2 then
  import ./complete.nix { inherit pkgs crane manifestFile; }
else
  current
  // {
    inherit doma;
    # Still what legacy clients fetch and verify before building a system, and what
    # nix/programs.sh checks and keeps in the permanent cache.
    inherit (checked) finished;
    programs = checked.programs // doma.replacements;
    archiveSource = source;
  }
