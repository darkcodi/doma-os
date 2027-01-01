# The menu with the versions, which the firmware starts before systemd-boot (`crates/boot-menu`), and the script that puts it
# on the disk and takes it away.
{
  lib,
  stdenv,
  runCommand,
  writeShellApplication,
  lld,
  linkFarm,
  coreutils,
  diffutils,
  efibootmgr,
  gnugrep,
  gnused,
  util-linux,
  # The toolchain of rust-toolchain.toml.
  rust,
  craneLib,
  # The source of crates/boot-menu and of what it uses, with their part of the lock file, and what that names.
  source,
  vendored,
  version,
  meta,
}:
let
  target = "x86_64-unknown-uefi";

  # The compiler of nixpkgs brings the library of Rust for Linux only. Two parts of it are enough for a program without a
  # system, and compiling those takes less than a minute.
  library =
    runCommand "rust-for-${target}"
      {
        nativeBuildInputs = [
          rust.cargo
          rust.rustc
          stdenv.cc
        ];
        # The library is written in the Rust of its own compiler, with everything that others can't use yet.
        env = {
          RUSTC_BOOTSTRAP = 1;
          CARGO_HOME = "/build/cargo";
          # With what the last step needs to make one small program of everything.
          RUSTFLAGS = "-Zforce-unstable-if-unmarked -Cembed-bitcode=yes";
        };
      }
      ''
        cp -r --no-preserve=mode ${rust.rustPlatform.rustLibSrc} library
        cd library
        cat > Cargo.toml <<END
        [workspace]
        resolver = "3"
        members = ["alloc"]
        exclude = ["compiler-builtins"]
        END
        rm -f Cargo.lock
        # Only for a compiler of C, which isn't needed here.
        sed -i -e '/^cc = /d' -e 's/^c = .*/c = []/' compiler-builtins/compiler-builtins/Cargo.toml
        cargo build --offline --release --target ${target} --package alloc --features compiler-builtins-mem \
          --target-dir /build/out
        mkdir -p $out/lib/rustlib/${target}/lib
        for name in core alloc compiler_builtins; do
          found=$(find /build/out/${target} -name "lib$name-*.rlib")
          [ "$(wc -l <<< "$found")" = 1 ]
          cp "$found" $out/lib/rustlib/${target}/lib/
        done
      '';

  menu =
    features:
    craneLib.mkCargoDerivation {
      pname = "doma-boot-menu";
      inherit version;
      # Crane would read it in `src`, and then something had to be built to work out a system.
      cargoTomlContents = builtins.readFile ../../crates/boot-menu/Cargo.toml;
      src = source;
      strictDeps = true;
      cargoVendorDir = vendored;
      cargoArtifacts = null;
      # The messages of a panic name files of the crates, and every computer would get all of those.
      nativeBuildInputs = [
        lld
        craneLib.removeReferencesToVendoredSourcesHook
      ];
      allowedReferences = [ ];
      env = {
        CARGO_PROFILE = "release";
        CARGO_TARGET_X86_64_UNKNOWN_UEFI_LINKER = "lld-link";
        # Only for the program, and not for what draws its pictures while it is built.
        CARGO_TARGET_X86_64_UNKNOWN_UEFI_RUSTFLAGS = "--sysroot ${library}";
      };
      buildPhaseCargoCommand = ''
        ${
          # A test can't wait half a minute until the firmware ends a menu that hangs. Only the program for tests is another one.
          lib.optionalString (lib.elem "trouble" features) ''
            substituteInPlace crates/boot-menu/src/firmware.rs \
              --replace-fail 'const WATCHDOG: usize = 30;' 'const WATCHDOG: usize = 5;'
          ''
        }cargoWithProfile build --offline --package doma-boot-menu --target ${target} ${
          lib.optionalString (features != [ ]) "--features ${lib.concatStringsSep "," features}"
        }
      '';
      doInstallCargoArtifacts = false;
      installPhaseCommand = ''
        install -Dm644 target/${target}/release/doma-boot-menu.efi $out/doma-boot-menu.efi
      '';
      meta = meta // {
        description = (lib.importTOML ../../crates/boot-menu/Cargo.toml).package.description;
      };
    };
in
{
  program = menu [ ];
  # For a test: it can be told to hang.
  breakable = menu [ "trouble" ];

  # What the compiler of a build server lacks for this program. `prepare-firmware --build` (tools/programs) gets it from here. It
  # isn't in nix/build-tools.nix, because cache.nixos.org doesn't have the library, and every build server would compile it.
  # A library fits only the compiler of its own version, and a build server has that of rust-toolchain.toml.
  tools =
    let
      wanted = (lib.importTOML ../../rust-toolchain.toml).toolchain.channel;
    in
    assert lib.assertMsg (rust.rustc.version == wanted)
      "The boot menu's library would be for Rust ${rust.rustc.version}, and rust-toolchain.toml wants ${wanted}.";
    linkFarm "doma-boot-menu-tools" {
      sysroot = library;
      linker = lld;
    };

  # Puts it on the disk, and takes it away.
  command = writeShellApplication {
    name = "doma-boot-menu";
    runtimeInputs = [
      coreutils
      diffutils
      efibootmgr
      gnugrep
      gnused
      util-linux
    ];
    text = builtins.readFile ./install.sh;
  };
}
