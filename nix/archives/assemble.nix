# One output per linked program, independent of the patch number and of its neighbors.
{
  pkgs,
  base,
  manifest,
  manifestFile,
  archives,
}:
let
  inherit (pkgs) lib;
  # Both Calculator and Mail have this runtime. These references must be real inputs,
  # so that Nix retains them when an old generation is collected.
  runtime = map lib.getLib [
    pkgs.libxkbcommon
    pkgs.glibc
    pkgs.stdenv.cc.cc
  ];
  replace =
    program: entry:
    pkgs.runCommandLocal "${program}-${entry.binarySha256}"
      {
        inherit base program runtime;
        inherit (entry)
          fileSize
          sha256
          unpackedSize
          binarySha256
          ;
        archive = archives.${program};
        allowedReferences = runtime;
      }
      ''
        # Only the executables. nativeBuildInputs would also pull in binutils development files.
        export PATH=${
          lib.makeBinPath [
            pkgs.zstd
            pkgs.binutils-unwrapped
          ]
        }:$PATH
        ${builtins.readFile ./unpack.sh}
      '';
  replacements = lib.mapAttrs replace manifest.programs;
  path = drv: builtins.unsafeDiscardStringContext drv.outPath;
in
pkgs.runCommandLocal "doma-${manifest.version}"
  {
    inherit (manifest) version;
    inherit (base) meta;
    pname = "doma";
    passthru = {
      inherit replacements;
      archiveBase = base;
      archives = lib.mapAttrsToList (name: item: {
        inherit (item) fileSize;
        path = path archives.${name};
        program = path replacements.${name};
      }) manifest.programs;
    };
  }
  ''
    mkdir -p "$out"
    cp -RP --no-preserve=mode,ownership ${base}/{bin,share} "$out/"
    ${lib.concatStrings (
      lib.mapAttrsToList (name: package: ''
        test -L "$out/bin/${name}"
        ln -sfn ${package}/bin/${name} "$out/bin/${name}"
      '') replacements
    )}
    sed -i "s|${base}/bin/|$out/bin/|g" "$out"/share/dbus-1/services/*.service
    cp ${manifestFile} "$out/share/doma/archives.json"
  ''
