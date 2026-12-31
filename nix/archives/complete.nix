# Do not mix the legacy package cache and a complete set from the build server.
{
  pkgs,
  crane,
  folder ? null,
  manifestFile ? null,
}:
let
  source = import ../package.nix { inherit pkgs crane; };
  artifacts = import ./artifacts.nix {
    inherit pkgs folder manifestFile;
    version =
      if folder != null then source.common.version else (pkgs.lib.importJSON manifestFile).version;
    names = source.artifactNames;
    runtime = source.common.buildInputs;
  };
in
import ../package.nix {
  inherit pkgs crane artifacts;
  folder = folder != null;
}
