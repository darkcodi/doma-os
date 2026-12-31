# Complete Cargo output. A release pins each input separately. The activation helper
# stages the corresponding files in a private Folder flake before Nix evaluates it.
{
  pkgs,
  names,
  version,
  runtime,
  manifestFile ? null,
  folder ? null,
}:
assert (manifestFile == null) != (folder == null);
let
  inherit (pkgs) lib;
  firmware = "doma-boot-menu.efi";
  # What `sudo` loads into itself. The recipe of the build server calls it `LIBRARY`.
  gate = "libdoma_sudo_gate.so";
  local = folder != null;
  wanted = names ++ [ firmware ] ++ lib.optional (!local && lib.hasSuffix ".0" version) "doma-try";
  manifest = import ./manifest.nix {
    inherit lib;
    names = wanted;
  } (lib.importJSON manifestFile);
  repository = "https://github.com/${import ../repository.nix}";
  # There is no cache of unsigned NARs on this route. Each download is fixed by
  # the source. Never substitute a prepared executable for its local verification.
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
  archives = lib.mapAttrs fetch manifest.programs;
  paths = folder + "/folder-programs";
  regular = lib.genAttrs wanted (_: "regular");
  raw = lib.genAttrs wanted (
    name:
    builtins.path {
      path = paths + "/${name}";
      inherit name;
      recursive = false;
    }
  );
  libraries = map lib.getLib (
    runtime
    ++ [
      pkgs.libglvnd
      pkgs.glibc
      pkgs.stdenv.cc.cc
    ]
  );
  assemble =
    program:
    pkgs.runCommandLocal "doma-assemble-${program}"
      (
        {
          inherit program;
          allowedReferences = if program == firmware then [ ] else libraries;
          meta.mainProgram = program;
          nativeBuildInputs = [
            pkgs.binutils-unwrapped
            pkgs.patchelf
          ]
          ++ lib.optional (!local) pkgs.zstd;
        }
        // (
          if local then
            {
              binary = raw.${program};
            }
          else
            {
              archive = archives.${program};
              inherit (manifest.programs.${program})
                fileSize
                sha256
                unpackedSize
                binarySha256
                ;
            }
        )
      )
      (
        ''
          set -euo pipefail
          export LC_ALL=C
          file="$out/bin/$program"
        ''
        + (
          if local then
            ''
              install -Dm600 "$binary" "$file"
            ''
          else
            ''
              complete=1 bash ${./unpack.sh}
            ''
        )
        + (
          if program == firmware then
            ''
              # Only a PE32+ EFI application for x86-64 may go to the system partition.
              objdump -p "$file" > headers
              grep -Eq 'file format pei-x86-64$' headers
              grep -Eq '^Subsystem[[:space:]]+0*a[[:space:]]+\(EFI application\)' headers
              mv "$file" "$out/$program"
              rmdir "$out/bin"
            ''
          else
            ''
              export interpreter=${pkgs.stdenv.cc.bintools.dynamicLinker}
              export libraries=${lib.makeLibraryPath libraries}
              export graphics=${
                lib.makeLibraryPath [
                  pkgs.libglvnd
                  pkgs.libgbm
                  pkgs.wayland
                ]
              }
              export pam=${lib.getLib pkgs.pam}/lib
              ${builtins.readFile ./runtime.sh}
            ''
            + lib.optionalString (program == gate) ''
              mkdir "$out/lib"
              mv "$file" "$out/lib/$program"
              rmdir "$out/bin"
            ''
        )
      );
  binaries = lib.genAttrs wanted assemble;
  path = drv: builtins.unsafeDiscardStringContext drv.outPath;
in
if pkgs.stdenv.hostPlatform.system != "x86_64-linux" then
  throw "Doma's Cargo programs need an x86-64 Linux computer."
else if local && (!(builtins.pathExists paths) || builtins.readDir paths != regular) then
  throw "This Folder needs a complete set of programs from the Doma build server."
else if
  local
  && (
    !(builtins.pathExists (folder + "/boot-inputs"))
    || builtins.readFile (folder + "/boot-inputs") != import ./boot-inputs.nix
  )
then
  throw "The installed boot menu doesn't match this Folder. Install a matching release first."
else if !local && manifest.system != pkgs.stdenv.hostPlatform.system then
  throw "The program archives target a different computer."
else
  {
    inherit binaries manifestFile version;
    recorded = {
      "boot-menu.efi" = "${binaries.${firmware}}/${firmware}";
      "boot-inputs" = builtins.toFile "doma-boot-inputs" (import ./boot-inputs.nix);
    }
    // lib.optionalAttrs local (
      lib.mapAttrs' (name: file: lib.nameValuePair "folder-programs/${name}" file) raw
    );
    downloads = lib.optionals (!local) (
      lib.mapAttrsToList (name: item: {
        inherit (item) fileSize;
        path = path archives.${name};
        program = path binaries.${name};
      }) (removeAttrs manifest.programs [ "doma-try" ])
    );
  }
