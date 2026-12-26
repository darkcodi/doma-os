# Doma's programs. All of them come from one Cargo workspace, and from one build of it.
{
  pkgs,
  # Its source.
  crane,
  lib ? pkgs.lib,
}:
let
  # The toolchain of rust-toolchain.toml. nixpkgs has several, and its default one is older.
  wanted = (lib.importTOML ../rust-toolchain.toml).toolchain.channel;
  rust = pkgs."rustPackages_${lib.replaceStrings [ "." ] [ "_" ] (lib.versions.majorMinor wanted)}";
  craneLib = (import crane { inherit pkgs; }).overrideScope (
    _: _: {
      inherit (rust)
        cargo
        rustc
        clippy
        rustfmt
        ;
    }
  );

  files = lib.fileset;
  # What the programs are made of. The rest of the repository isn't, so a better sentence in the docs compiles nothing.
  code = files.unions [
    ../Cargo.toml
    ../Cargo.lock
    ../apps
    ../cli
    ../compositor
    ../crates
    ../services
  ];
  # The tests also compare the code with the documentation and the example profile.
  codeAndTests = files.unions [
    code
    ../README.md
    ../design
    ../docs
    ../flake.lock
    ../nix/programs.sh
    ../profiles
    ../rust-toolchain.toml
    ../tests
  ];
  source =
    fileset:
    files.toSource {
      root = ../.;
      inherit fileset;
    };

  manifest = lib.importTOML ../Cargo.toml;

  common = {
    pname = "doma";
    inherit (manifest.workspace.package) version;
    src = source code;
    strictDeps = true;
    cargoVendorDir = craneLib.vendorCargoDeps {
      src = source code;
      # Dependencies from Git. With a hash, they are downloaded when something is built. Without one, that would happen
      # while a system is worked out, and then no version could be worked out without a network.
      outputHashes = {
        "git+https://github.com/Smithay/smithay?rev=907cdaa774f9d7d62a2767a4de98bd4c6780df12#907cdaa774f9d7d62a2767a4de98bd4c6780df12" =
          "sha256-r05waY/EGFVaO0FqpAT/jG3G5wmS128uG9dH94JM+uo=";
      };
    };
    nativeBuildInputs = [
      pkgs.pkg-config
      # For the bindings of PipeWire, which are made from its headers.
      rust.rustPlatform.bindgenHook
    ];
    buildInputs = with pkgs; [
      libdisplay-info
      libgbm
      libinput
      libxkbcommon
      pam
      pipewire
      pixman
      seatd
      udev
      wayland
    ];
  };

  # What the dependencies compile to. Editing Doma reuses it, a new dependency starts it over.
  releaseDeps = craneLib.buildDepsOnly (
    common
    // {
      pname = "doma-release";
      doCheck = false;
      buildPhaseCargoCommand = "cargoWithProfile build --locked";
    }
  );
  devDeps = craneLib.buildDepsOnly (
    common
    // {
      pname = "doma-dev";
      env.CARGO_PROFILE = "dev";
      buildPhaseCargoCommand = ''
        cargoWithProfile check --locked --all-targets
        cargoWithProfile build --locked
      '';
    }
  );

  # What tests start by its name.
  testTools = with pkgs; [
    acl
    btrfs-progs
    bubblewrap
    cargo-nextest
    (lib.getBin dbus)
    git
    jq
    openssh
    (lib.getBin pipewire)
    python3Minimal
    util-linux
  ];
  # Nix builds in a folder with next to nothing around it, but Doma's sandboxes and scripts are made for a computer with a
  # `/usr` and time zones. So the tests get a sandbox of their own with both, inside the one of Nix.
  usr = pkgs.buildEnv {
    name = "usr-for-tests";
    paths =
      testTools
      ++ (with pkgs; [
        bash
        coreutils
        findutils
        gawk
        gnugrep
        gnused
        gnutar
      ]);
    pathsToLink = [ "/bin" ];
    # One link, because a folder full of links is no database of time zones for Doma's programs.
    postBuild = ''
      mkdir -p $out/share
      ln -s ${pkgs.tzdata.out}/share/zoneinfo $out/share/zoneinfo
    '';
  };
  # What `dbus-run-session` starts. The one of nixpkgs has nothing in it but a hint to this place.
  bus = pkgs.writeText "session.conf" ''
    <busconfig>
      <type>session</type>
      <listen>unix:tmpdir=/tmp</listen>
      <auth>EXTERNAL</auth>
      <standard_session_servicedirs/>
      <policy context="default">
        <allow send_destination="*" eavesdrop="true"/>
        <allow eavesdrop="true"/>
        <allow own="*"/>
      </policy>
    </busconfig>
  '';
  ordinary = lib.concatStringsSep " " [
    "bwrap --dev-bind /dev /dev --proc /proc --dir /run/user --bind /tmp /tmp --bind /build /build"
    "--setenv USER nixbld --setenv LD_LIBRARY_PATH ${lib.getLib pkgs.pam}/lib"
    "--ro-bind /nix /nix --ro-bind /build/etc /etc --ro-bind /bin /bin --ro-bind ${usr} /usr --remount-ro /"
  ];
  # Nix refuses to set the setuid bit, also in a file that is only there to be copied. `cargo test` runs these.
  needSetuid = [
    "copies_everything_with_all_that_belongs_to_it"
    "nothing_about_a_file_changes"
    "a_copy_replaces_nothing_and_keeps_time_and_permission_to_run"
    "links_and_programs_stay_what_they_are"
  ];

  # Every crate that is a program. New ones are found by themselves. `tests/stage.sh` takes the same ones.
  crates = [
    ../cli
    ../compositor
  ]
  ++
    lib.concatMap
      (
        folder:
        map (name: folder + "/${name}") (
          lib.attrNames (lib.filterAttrs (_: kind: kind == "directory") (builtins.readDir folder))
        )
      )
      [
        ../apps
        ../services
      ];
  # Its programs, as `{ package, name }`.
  programsOf =
    crate:
    let
      manifest = lib.importTOML (crate + "/Cargo.toml");
      package = manifest.package.name;
      # Without a list, Cargo makes one program of `src/main.rs`.
      bins = manifest.bin or [ { name = package; } ];
      # An empty program would end at once, and the session would take that for a part that works.
      isWritten =
        bin:
        !lib.elem "fn main() {}" (
          lib.splitString "\n" (builtins.readFile (crate + "/${bin.path or "src/main.rs"}"))
        );
    in
    map (bin: {
      inherit package;
      inherit (bin) name;
    }) (lib.filter isWritten bins);
  # greetd does the job of the login service.
  programs = lib.filter (program: program.name != "doma-login-service") (
    lib.concatMap programsOf crates
  );
  names = map (program: program.name) programs;

  # Bus names that a program answers to. The session's own bus starts these programs when somebody asks for them:
  # through systemd in a session, and directly on a virtual screen.
  onDemand = {
    "os.doma.Profile" = "doma-profile-service";
    "os.doma.Confirm" = "doma-confirm";
    "org.freedesktop.Notifications" = "doma-notifications";
    "org.freedesktop.impl.portal.desktop.doma" = "doma-portal";
  };
  # Those that run as root are only ever started by systemd.
  asRoot = {
    "os.doma.Activation" = "doma-activation-helper";
    "os.doma.Folders" = "doma-folder-helper";
  };

  # What is beside the programs. The same in every build, so changing one of these files compiles nothing.
  share = pkgs.runCommand "doma-share" { } (
    ''
      mkdir -p $out/share/doma $out/share/dbus-1/{services,system-services,system.d}
      cp -r ${../crates/look/assets} $out/share/doma/look
      ln -s look/wallpapers $out/share/doma/wallpapers
      cp ${../services/session-manager/session.toml} $out/share/doma/session.toml
      cp ${../crates/profile/tests/data/schema.json} $out/share/doma/schema.json
      cp ${pkgs.writeText "os.doma.conf" policy} $out/share/dbus-1/system.d/os.doma.conf
    ''
    + lib.optionalString (builtins.pathExists ../services/portal/data/doma.portal) ''
      mkdir -p $out/share/xdg-desktop-portal/portals
      cp ${../services/portal/data/doma.portal} $out/share/xdg-desktop-portal/portals/doma.portal
      cp ${../services/portal/data/doma-portals.conf} $out/share/xdg-desktop-portal/doma-portals.conf
    ''
    + lib.concatStrings (
      lib.mapAttrsToList (bus: program: ''
        cat > $out/share/dbus-1/system-services/${bus}.service <<EOF
        [D-BUS Service]
        Name=${bus}
        Exec=/run/current-system/sw/bin/false
        User=root
        SystemdService=${program}.service
        EOF
      '') asRoot
    )
  );
  policy = ''
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
     "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
    <busconfig>
      <!-- Only root can be one of Doma's helpers. -->
      <policy user="root">
        ${lib.concatMapStringsSep "\n    " (bus: ''<allow own="${bus}"/>'') (lib.attrNames asRoot)}
      </policy>
      <!-- Anyone can ask. The helpers themselves refuse everyone but the owner of the computer. -->
      <policy context="default">
        ${lib.concatMapStringsSep "\n    " (bus: ''<allow send_destination="${bus}"/>'') (
          lib.attrNames asRoot
        )}
      </policy>
    </busconfig>
  '';

  # What the programs look for at run time by a name and not by a path.
  opened = lib.makeLibraryPath [
    pkgs.libglvnd
    pkgs.libgbm
    pkgs.wayland
  ];

  build =
    {
      deps,
      profile,
      pname ? "doma",
      # Crates to build. All of them if there are none.
      packages ? [ ],
    }:
    craneLib.buildPackage (
      common
      // {
        inherit pname;
        cargoArtifacts = deps;
        env.CARGO_PROFILE = profile;
        cargoExtraArgs = lib.concatStringsSep " --package " ([ "--locked" ] ++ packages);
        # `checks` runs the tests, with everything they need around them.
        doCheck = false;
        # Stand-ins for tests and tools for developing are in the workspace, too. In a real system, somebody could mistake
        # one of them for the real thing.
        postInstall = ''
          for program in "$out"/bin/*; do
            case " ${toString names} " in
              *" ''${program##*/} "*) ;;
              *) rm "$program" ;;
            esac
          done
        '';
        postFixup = ''
          if [ -e $out/bin/doma-compositor ]; then
            patchelf --add-rpath ${opened} $out/bin/doma-compositor
          fi
          # Linked by its exact name, which the linker of nixpkgs doesn't note down.
          if [ -e $out/bin/doma-check-password ]; then
            patchelf --add-rpath ${lib.getLib pkgs.pam}/lib $out/bin/doma-check-password
          fi
          # A library that is missing would only be noticed when somebody starts the program.
          for program in $out/bin/*; do
            if ${lib.getExe' pkgs.glibc.bin "ldd"} "$program" | grep "not found"; then
              echo "$program doesn't find these libraries." >&2
              exit 1
            fi
          done
        '';
        meta = {
          description = "The programs of Doma OS";
          homepage = "https://github.com/${import ./repository.nix}";
          license = lib.licenses.mit;
          platforms = lib.platforms.linux;
        };
      }
    );

  # The programs together with what they need beside them. The session manager finds its own build by where it is, so it
  # has to be one folder with real files in `bin`.
  whole =
    { extras }:
    built:
    pkgs.runCommand "doma-${common.version}"
      {
        inherit (built) version meta;
        pname = "doma";
        passthru.unwrapped = built;
      }
      (
        ''
          mkdir -p $out/share/dbus-1/services
          cp -r ${built}/bin $out/bin
          cp -r ${share}/share/* --no-preserve=mode $out/share/
        ''
        + lib.optionalString extras ''
          ln -s ${catalog} $out/share/doma/catalog.bin
          ln -s ${catalog.pictures} $out/share/doma/app-pictures
        ''
        + lib.concatStrings (
          lib.mapAttrsToList (bus: program: ''
            if [ -e $out/bin/${program} ]; then
              cat > $out/share/dbus-1/services/${bus}.service <<EOF
            [D-BUS Service]
            Name=${bus}
            Exec=$out/bin/${program}
            SystemdService=${program}.service
            EOF
            fi
          '') onDemand
        )
      );

  # All apps there are, for Software and Search.
  catalog = import ./catalog { inherit pkgs; };

  released = build {
    deps = releaseDeps;
    profile = "release";
  };
  quick = build {
    deps = devDeps;
    profile = "dev";
  };

  # Doma as it is installed.
  doma = whole { extras = true; } released;
  # greetd puts the display into text mode, for greeters that are made of text. That shows a black console, until Doma's
  # greeter has drawn itself a second or two later.
  greetd = pkgs.greetd.overrideAttrs (old: {
    postPatch = (old.postPatch or "") + ''
      substituteInPlace greetd/src/server.rs greetd/src/session/worker.rs \
        --replace-fail "KdMode::Text" "KdMode::Graphics"
    '';
  });
  # What shows while the computer starts.
  splash = pkgs.callPackage ./splash { };
in
{
  inherit
    craneLib
    rust
    common
    releaseDeps
    devDeps
    testTools
    doma
    greetd
    splash
    ;

  # Everything in a system that nobody but Doma offers ready-made (`nix/programs.sh`).
  finished = [
    doma
    greetd
    splash.theme
  ];

  # The same without the slow optimizations, for tests in a virtual machine while something is being written.
  doma-quick = whole { extras = true; } quick;
  # Only what the system itself needs: enough for tests about starting, signing in and kept folders.
  doma-system = whole { extras = false; } (build {
    deps = devDeps;
    profile = "dev";
    pname = "doma-system";
    packages = [
      "doma-activation-helper"
      "doma-folder-helper"
      "doma-session-manager"
    ];
  });

  # Each program alone.
  programs = lib.genAttrs (lib.unique (map (program: program.package) programs)) (
    pname:
    build {
      inherit pname;
      packages = [ pname ];
      deps = releaseDeps;
      profile = "release";
    }
  );

  # Calls everything of the installer that writes to a disk, for a test on disks that don't exist.
  virtual-disks = craneLib.buildPackage (
    common
    // {
      pname = "doma-virtual-disks";
      cargoArtifacts = devDeps;
      env.CARGO_PROFILE = "dev";
      cargoExtraArgs = "--locked --package doma-installer --example virtual_disks";
      doCheck = false;
      doNotPostBuildInstallCargoBinaries = true;
      installPhaseCommand = ''
        install -D target/debug/examples/virtual_disks $out/bin/virtual_disks
      '';
    }
  );

  checks = {
    formatting = craneLib.cargoFmt {
      inherit (common) pname version;
      src = source code;
    };
    clippy = craneLib.cargoClippy (
      common
      // {
        src = source codeAndTests;
        cargoArtifacts = devDeps;
        env.CARGO_PROFILE = "dev";
        cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
      }
    );
    tests = craneLib.mkCargoDerivation (
      common
      // {
        pname = "doma-tests";
        src = source codeAndTests;
        cargoArtifacts = devDeps;
        env.CARGO_PROFILE = "dev";
        nativeBuildInputs = common.nativeBuildInputs ++ testTools;
        buildPhaseCargoCommand = ''
          cargoWithProfile test --locked --workspace --no-run
          cp -r /etc /build/etc
          chmod -R u+w /build/etc
          # Whoever builds has no shell, and the SSH server of a test lets nobody in without one.
          sed 's#/noshell$#/bin/sh#' /etc/passwd > /build/etc/passwd
          install -D ${bus} /build/etc/dbus-1/session.conf
          ${ordinary} cargo test --profile dev --locked --workspace --no-fail-fast -- \
            ${lib.concatMapStringsSep " " (name: "--skip ${name}") needSetuid}
        '';
        doInstallCargoArtifacts = false;
        installPhaseCommand = "touch $out";
      }
    );
  };
}
