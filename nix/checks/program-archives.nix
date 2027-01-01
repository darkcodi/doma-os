# No network, release build or Rust toolchain. Use a small ELF file that is in the build
# environment already. Even when malformed, a tar file must never choose a destination.
{ pkgs }:
let
  inherit (pkgs) lib;
  parse = import ../archives/manifest.nix { inherit lib; };
  sha256 = lib.concatStrings (lib.replicate 64 "a");
  entry = name: {
    inherit sha256;
    bucket = "programs-2";
    archive = "${name}-${sha256}.tar.zst";
    binarySha256 = sha256;
    fileSize = 123;
    unpackedSize = 456;
  };
  manifest = {
    format = 1;
    version = "0.2.8";
    system = "x86_64-linux";
    base = lib.substring 0 40 sha256;
    source = lib.concatStrings (lib.replicate 40 "b");
    baseNarHash = lib.fakeHash;
    programs = { };
  };
  withApp = manifest // {
    programs.doma-calculator = entry "doma-calculator";
  };
  names = [
    "doma-activation-helper"
    "doma-boot-menu.efi"
    "doma-splash"
  ];
  parseAll = import ../archives/manifest.nix { inherit lib names; };
  complete =
    removeAttrs manifest [
      "base"
      "baseNarHash"
    ]
    // {
      format = 2;
      programs = lib.genAttrs names entry;
    };
  changed = fields: manifest // { programs.doma-calculator = entry "doma-calculator" // fields; };
  rejects = value: !(builtins.tryEval value).success;
  drv = outPath: { inherit outPath; };
  base = {
    programs.doma-calculator = drv "calculator";
    programs.doma-mail = drv "mail";
    finished = [
      (drv "whole")
      (drv "menu")
    ];
  };
  published = lib.genAttrs [ "calculator" "mail" "whole" "menu" ] (_: {
    narHash = lib.fakeHash;
  });
  current = base // {
    programs = base.programs // {
      doma-calculator = drv "changed";
    };
    withPrograms =
      replacements:
      if replacements == { inherit (base.programs) doma-calculator; } then
        drv "whole"
      else
        drv "different";
  };
  checked =
    changes:
    import ../archives/compatible.nix (
      {
        inherit
          lib
          current
          base
          published
          ;
        inherit (withApp) programs;
        listed = published;
      }
      // changes
    );
  original = pkgs.runCommandLocal "archive-base" { } ''
    mkdir -p "$out"/{bin,share/doma,share/dbus-1/services}
    ln -s ${pkgs.coreutils}/bin/true "$out/bin/doma-calculator"
    ln -s ${pkgs.coreutils}/bin/false "$out/bin/doma-explorer"
    echo "Exec=$out/bin/doma-explorer" > "$out/share/dbus-1/services/example.service"
  '';
  unchanged = import ../archives/assemble.nix {
    inherit pkgs manifest;
    base = original;
    manifestFile = builtins.toFile "archives.json" (builtins.toJSON manifest);
    archives = { };
  };
  # The first Folder build has no previous marker in the store. Its hash
  # must be a plain input, otherwise the assembly guard rejects the extra job.
  folder = import ../package.nix {
    inherit pkgs;
    crane = null;
    folder = true;
    artifacts = {
      inherit (manifest) version;
      manifestFile = null;
      binaries = lib.genAttrs folder.artifactNames (_: pkgs.hello);
    };
  };
  folderInputs = builtins.attrNames (builtins.getContext folder.doma.buildCommand);
  # With a pin, tests must use those binaries too. Leaving Crane unavailable
  # catches a test desktop that accidentally pulls in a new Cargo build.
  pinned = import ../package.nix {
    inherit pkgs;
    crane = throw "Compiling programs for a pinned test";
    artifacts = folder.artifacts // {
      manifestFile = builtins.toFile "sample.json" "{}";
    };
  };
in
assert lib.any (lib.hasSuffix "-doma-folder-base") folderInputs;
assert pinned.doma-quick.outPath == pinned.doma.outPath;
assert lib.hasInfix (builtins.unsafeDiscardStringContext pkgs.hello.outPath)
  pinned.doma-system.buildCommand;
assert parse manifest == manifest && parse withApp == withApp;
assert parseAll complete == complete;
assert lib.all (value: rejects (parseAll value)) [
  withApp
  (complete // { programs = removeAttrs complete.programs [ "doma-splash" ]; })
  (
    complete
    // {
      programs = complete.programs // {
        rogue = entry "rogue";
      };
    }
  )
  (complete // { base = manifest.base; })
  (
    complete
    // {
      programs = complete.programs // {
        doma-splash = entry "doma-activation-helper";
      };
    }
  )
];
assert (parse (manifest // { programs.doma-mail = entry "doma-mail"; })).programs ? doma-mail;
assert lib.all (value: rejects (parse value)) [
  (manifest // { format = 2; })
  (manifest // { system = "aarch64-linux"; })
  (manifest // { base = "HEAD"; })
  (manifest // { source = "HEAD"; })
  (removeAttrs manifest [ "source" ])
  (manifest // { baseNarHash = "sha256-bad"; })
  (manifest // { programs.doma-activation-helper = entry "doma-activation-helper"; })
  (changed { bucket = "../programs"; })
  (changed { archive = "doma-mail-${sha256}.tar.zst"; })
  (changed { fileSize = -1; })
  (changed { unpackedSize = 536870913; })
  (changed { binarySha256 = "wrong"; })
  (changed { url = "file:///tmp"; })
];
assert checked { } == base;
assert rejects (checked {
  programs = { };
});
assert rejects (checked {
  listed = null;
});
assert rejects (checked {
  listed = removeAttrs published [ "whole" ];
});
assert rejects (checked {
  current = current // {
    withPrograms = _: drv "changed-service";
  };
});
assert unchanged.archives == [ ] && unchanged.archiveBase == original;
pkgs.runCommandLocal "doma-program-archives" { base = original; } ''
  export PATH=${
    lib.makeBinPath [
      pkgs.zstd
      pkgs.binutils-unwrapped
    ]
  }:$PATH
  test "$(readlink ${unchanged}/bin/doma-explorer)" = "$(readlink "$base/bin/doma-explorer")"
  grep -Fx 'Exec=${unchanged}/bin/doma-explorer' ${unchanged}/share/dbus-1/services/example.service
  test -s ${unchanged}/share/doma/archives.json

  mkdir bin
  export program=doma-calculator archive="$PWD/packed.tar.zst"
  cp -L "$base/bin/$program" bin/
  hash() { sha256sum "$1" | cut -d' ' -f1; }
  pack() {
    tar --format=ustar --zstd -cf "$archive" "$@"
    export fileSize=$(stat -c %s "$archive") sha256=$(hash "$archive")
    export unpackedSize=$(stat -c %s "bin/$program") binarySha256=$(hash "bin/$program")
  }
  unpack() { out="$PWD/$1" bash ${../archives/unpack.sh}; }
  refused() {
    if unpack "$1"; then echo "Accepted $1" >&2; exit 1; fi
    test ! -x "$1/bin/$program"
  }

  pack "bin/$program"
  unpack valid
  cmp "valid/bin/$program" "$base/bin/$program"
  test -x "valid/bin/$program"
  fileSize=1 refused compressed-size
  sha256=$binarySha256 refused compressed-hash
  binarySha256=$sha256 refused binary-hash
  unpackedSize=1 refused binary-size
  touch extra
  pack "bin/$program" extra
  refused additional-member
  pack extra
  refused wrong-name
  cp -f ${pkgs.bash}/bin/bash "bin/$program"
  pack "bin/$program"
  refused different-runtime
  ln -sfn "$base/bin/$program" "bin/$program"
  pack "bin/$program"
  refused symlink
  # Use a small ELF with only libc. Its previous loader and library paths
  # must be gone and the libraries opened by name must survive shrinking.
  export PATH=${lib.makeBinPath [ pkgs.patchelf ]}:$PATH
  export interpreter=${pkgs.stdenv.cc.bintools.dynamicLinker}
  export libraries=${lib.makeLibraryPath [ pkgs.glibc ]}
  export graphics=${
    lib.makeLibraryPath [
      pkgs.libglvnd
      pkgs.libgbm
      pkgs.wayland
    ]
  }
  export pam=${lib.getLib pkgs.pam}/lib
  for program in doma-compositor doma-check-password; do
    file=$PWD/$program
    install -m600 ${pkgs.hello}/bin/hello "$file"
    patchelf --set-rpath /server --set-interpreter /server/loader "$file"
    (set -euo pipefail; source ${../archives/runtime.sh})
    test -x "$file"
    case "$program" in
      doma-compositor) expected=$graphics ;;
      doma-check-password) expected=$pam ;;
    esac
    test "$(patchelf --print-rpath "$file")" = "$libraries:$expected"
  done
  # An app in a room can have a glibc of its own in LD_LIBRARY_PATH. The one here stands for that: nothing can start with it.
  mkdir foreign
  echo "int nothing;" > foreign/libc.c
  ${pkgs.stdenv.cc}/bin/cc -shared -nostdlib -Wl,-soname,libc.so.6 -o foreign/libc.so.6 foreign/libc.c
  program=doma-outside
  file=$PWD/$program
  install -m600 ${pkgs.hello}/bin/hello "$file"
  patchelf --set-rpath ${lib.getLib pkgs.glibc}/lib "$file"
  chmod 700 "$file"
  if LD_LIBRARY_PATH=$PWD/foreign "$file"; then echo "The foreign glibc is harmless" >&2; exit 1; fi
  (set -euo pipefail; source ${../archives/runtime.sh})
  LD_LIBRARY_PATH=$PWD/foreign "$file"
  # What `sudo` loads is a library, and a program can't take its name.
  program=libdoma_sudo_gate.so
  file=$PWD/$program
  install -m600 ${lib.getLib pkgs.stdenv.cc.cc}/lib/libgcc_s.so.1 "$file"
  (set -euo pipefail; source ${../archives/runtime.sh})
  test "$(patchelf --print-rpath "$file")" = "$libraries"
  install -m600 ${pkgs.hello}/bin/hello "$file"
  if (set -euo pipefail; source ${../archives/runtime.sh}); then echo "Accepted a program" >&2; exit 1; fi
  touch "$out"
''
