# The installed desktop and its inputs. Complete Cargo sets supply all programs,
# including the tools used to generate data. Keep the old recipes for old lists and tests.
{
  pkgs,
  # Its source.
  crane,
  lib ? pkgs.lib,
  # Photos of phones (HEIC). Their format has patents, so a build can be without the part that reads them: then Doma says that
  # it can't show this kind of picture yet. See docs/DECISIONS.md.
  heic ? true,
  folder ? false,
  server ? false,
  artifacts ? null,
}:
assert !server || folder;
let
  assembled = artifacts != null;
  # On the Cargo route no unsigned substitute may replace local assembly.
  runCommand = if assembled then pkgs.runCommandLocal else pkgs.runCommand;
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
    ../AGENTS.md
    ../LICENSE
    ../README.md
    ../design
    ../docs
    ../flake.lock
    ../nix/boot-menu/install.sh
    ../nix/build-tools.sh
    ../nix/catalog/sources.json
    ../nix/modules/boot.nix
    ../nix/modules/boot-menu.nix
    ../nix/modules/keep-password.sh
    ../nix/modules/root-reset.sh
    ../nix/modules/projects.bash
    ../nix/programs.sh
    ../nix/side-by-side.sh
    ../tools/programs/metadata.txt
    ../nix/modules/wifi-secret.sh
    ../nix/splash/doma.script
    ../nix/splash/size.sh
    ../nix/splash/steps.toml
    ../nix/starter
    ../nix/tests/lib/drive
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
        "git+https://github.com/alacritty/alacritty?rev=407c3980a89f5e938d0bc3facfa2222fe0af2a79#407c3980a89f5e938d0bc3facfa2222fe0af2a79" =
          "sha256-mE/BQTku6Em4cT046VcPsDs8QvoY9eygBD5lxhCDLPw=";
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
  }
  // lib.optionalAttrs folder {
    # With ThinLTO, Cargo can use different kinds of code for a library depending on the final
    # program. Even the same toolkit built with --lib then has to be compiled again for --bin.
    CARGO_PROFILE_RELEASE_LTO = "off";
  };

  # What the dependencies compile to. Editing Doma reuses it, a new dependency starts it over.
  releaseDeps = craneLib.buildDepsOnly (
    common
    // {
      pname = "doma-release";
      doCheck = false;
      buildPhaseCargoCommand = "cargoWithProfile build --locked --workspace${leftOut}";
      # Every program starts with a copy. Links to these files are there at once, and unpacking an archive takes seconds.
      installCargoArtifactsMode = "use-symlink";
      dontFixup = true;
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
    util-linux
    (lib.getBin wireplumber)
    xdg-dbus-proxy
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
  # The tests of rooms ask Nix for the libraries of an app and of the programs it starts.
  # Give them a private database with the references of the actual tools in this build.
  roomPaths = pkgs.closureInfo {
    rootPaths = [
      usr
      pkgs.stdenv.cc.cc.lib
    ]
    ++ pkgs.stdenv.initialPath
    ++ map lib.getLib common.buildInputs;
  };
  roomTools = pkgs.writeShellScriptBin "nix-store" ''
    exec ${pkgs.nix}/bin/nix-store --store 'local?root=/build/room-store' "$@"
  '';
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
  # Nix refuses to set the setuid bit and extended attributes, also of a file that is only there to be copied. `cargo test` runs
  # these.
  refusedByNix = [
    "a_wallpaper_from_outside_is_copied_once"
    "a_wallpaper_that_was_only_tried_leaves_nothing_behind"
    "everything_about_a_filled_folder_is_seen"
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
  ++ foldersIn ../apps
  ++ foldersIn ../services;
  foldersIn =
    folder:
    map (name: folder + "/${name}") (
      lib.attrNames (lib.filterAttrs (_: kind: kind == "directory") (builtins.readDir folder))
    );
  # All crates of the workspace, by their names.
  members = lib.listToAttrs (
    map (
      folder:
      let
        manifest = lib.importTOML (folder + "/Cargo.toml");
      in
      lib.nameValuePair manifest.package.name { inherit folder manifest; }
    ) (crates ++ foldersIn ../crates)
  );
  # These crates and the ones of the workspace that they use, directly or not. What only their tests use doesn't count.
  withWhatTheyUse =
    names:
    let
      uses =
        manifest:
        lib.filter (name: members ? ${name}) (
          lib.concatMap (
            part:
            lib.mapAttrsToList (name: wanted: wanted.package or name) (
              part.dependencies or { } // part.build-dependencies or { }
            )
          ) ([ manifest ] ++ lib.attrValues manifest.target or { })
        );
      keys = map (key: {
        inherit key;
      });
    in
    map ({ key }: key) (
      lib.genericClosure {
        startSet = keys names;
        operator = { key }: keys (uses members.${key}.manifest);
      }
    );
  # What a crate reads from the folder of another one that it doesn't use.
  readsToo.doma-compositor = ../services/app-proxy/protocol;
  readsToo.doma-activation-helper = ../services/build-server/src/folder/recipe.rs;
  # What a finished program is never compiled together with, because Cargo would give it the features that only tests may have. The recipe of
  # the build server says which ones.
  leftOut =
    let
      recipe = builtins.readFile ../services/build-server/src/folder/recipe.rs;
      list = lib.elemAt (lib.splitString "pub const LEFT_OUT: &[&str] = &[" recipe) 1;
      names = lib.filter (name: members ? ${name}) (
        lib.splitString "\"" (lib.head (lib.splitString "];" list))
      );
    in
    assert names != [ ];
    lib.concatMapStrings (name: " --exclude ${name}") names;
  # The source of these crates, with what they use. Cargo wants to see the whole workspace, so of the other crates there is
  # the manifest, and a program that does nothing. A change to their code changes nothing here, and tests aren't there at
  # all, but for `more`.
  sourceOf = sourceWith [ ];
  sourceWith =
    more: names:
    let
      needed = withWhatTheyUse names;
      withoutTests =
        name:
        let
          inherit (members.${name}) folder;
        in
        lib.foldl' (rest: part: files.difference rest (files.maybeMissing (folder + "/${part}"))) folder [
          "benches"
          "examples"
          "tests"
        ];
    in
    pkgs.runCommand "source" { } ''
      cp -r --no-preserve=mode ${craneLib.mkDummySrc common} $out
      cp -r --no-preserve=mode ${
        source (
          files.unions (
            [ ../Cargo.toml ]
            ++ more
            ++ map withoutTests needed
            ++ lib.attrValues (lib.getAttrs (lib.filter (name: readsToo ? ${name}) needed) readsToo)
          )
        )
      }/. $out
    '';

  # Its programs, as `{ package, name }`.
  programsOf =
    crate:
    let
      manifest = lib.importTOML (crate + "/Cargo.toml");
      package = manifest.package.name;
      # Without a list, Cargo makes one program of `src/main.rs`.
      listed = manifest.bin or [ { name = package; } ];
      # And one of each file in `src/bin`, also if there is a list that doesn't name it.
      inBin = lib.optionalAttrs (builtins.pathExists (crate + "/src/bin")) (
        builtins.readDir (crate + "/src/bin")
      );
      others = lib.filter (bin: !lib.any (one: one.name == bin.name) listed) (
        map (file: {
          name = lib.removeSuffix ".rs" file;
          path = "src/bin/${file}";
        }) (lib.attrNames (lib.filterAttrs (file: _: lib.hasSuffix ".rs" file) inBin))
      );
      bins = listed ++ others;
      # An empty program would end at once, and the session would take that for a part that works.
      isWritten =
        bin:
        !lib.elem "fn main() {}" (
          lib.splitString "\n" (builtins.readFile (crate + "/${bin.path or "src/main.rs"}"))
        );
      # Such as a made-up `op`.
      isForTests = bin: lib.elem "fake" (bin.required-features or [ ]);
    in
    map (bin: {
      inherit package;
      inherit (bin) name;
    }) (lib.filter (bin: isWritten bin && !isForTests bin) bins);
  # greetd does the job of the login service.
  programs = lib.filter (program: program.name != "doma-login-service") (
    lib.concatMap programsOf crates
  );
  # Bus names that a program answers to. The session's own bus starts these programs when somebody asks for them:
  # through systemd in a session, and directly on a virtual screen.
  onDemand = {
    "os.doma.Profile" = "doma-profile-service";
    "os.doma.Confirm" = "doma-confirm";
    "os.doma.Permissions" = "doma-permission-service";
    "os.doma.Ask" = "doma-ask";
    "org.freedesktop.Notifications" = "doma-notifications";
    "org.freedesktop.impl.portal.desktop.doma" = "doma-portal";
  };
  # Those that run as root are only ever started by systemd.
  asRoot = {
    "os.doma.Activation" = "doma-activation-helper";
    "os.doma.Folders" = "doma-folder-helper";
    "os.doma.Starts" = "doma-starts";
    "os.doma.Guard" = "doma-guard-service";
  };

  # What is beside the programs. The same in every build, so changing one of these files compiles nothing.
  share = runCommand "doma-share" { } (
    ''
      mkdir -p $out/share/{applications,doma} $out/share/dbus-1/{services,system-services,system.d}
      cp -r ${../crates/look/assets} $out/share/doma/look
      ln -s look/wallpapers $out/share/doma/wallpapers
      cp ${../services/session-manager/session.toml} $out/share/doma/session.toml
      cp ${../crates/profile/tests/data/schema.json} $out/share/doma/schema.json
      cp ${../apps/terminal/data/terminal.desktop} $out/share/applications/terminal.desktop
      cp ${../apps/notepad/data/notepad.desktop} $out/share/applications/notepad.desktop
      cp ${../apps/paint/data/paint.desktop} $out/share/applications/paint.desktop
      cp ${../apps/viewer/data/viewer.desktop} $out/share/applications/viewer.desktop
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

  # The source of crates that make something for the start of a computer, and the versions of what they use. They use no other
  # crate of the workspace. A build of them sees nothing else, and not the whole lock file either. Otherwise a new dependency
  # of any app would make the pictures anew, and with them what every computer starts with.
  alone =
    names: more:
    let
      # `name`, or `name version` where the lock file has several.
      locked =
        wanted:
        let
          parts = lib.splitString " " wanted;
          fits = package: lib.length parts == 1 || package.version == lib.elemAt parts 1;
        in
        map (package: {
          key = "${package.name} ${package.version}";
          inherit package;
        }) (lib.filter fits packages.${lib.head parts});
      packages = lib.groupBy (package: package.name) lock.package;
      lock = lib.importTOML ../Cargo.lock;
      cargoLock = lock // {
        package = map ({ package, ... }: package) (
          lib.genericClosure {
            startSet = lib.concatMap locked names;
            operator = { package, ... }: lib.concatMap locked package.dependencies or [ ];
          }
        );
      };
      uses = lib.mergeAttrsList (
        lib.concatMap (
          name:
          let
            inherit (members.${name}) manifest;
          in
          [
            manifest.dependencies or { }
            manifest.build-dependencies or { }
            manifest.dev-dependencies or { }
          ]
        ) names
      );
      workspace = craneLib.writeTOML "Cargo.toml" {
        workspace = manifest.workspace // {
          members = map (name: "crates/${baseNameOf members.${name}.folder}") names;
          dependencies = lib.intersectAttrs uses manifest.workspace.dependencies;
        };
        profile.release = manifest.profile.release;
      };
    in
    {
      source = pkgs.runCommand "source" { } ''
        mkdir -p $out
        cp -r --no-preserve=mode ${
          source (
            files.unions (
              more
              ++ map (
                name:
                let
                  inherit (members.${name}) folder;
                in
                files.difference folder (files.maybeMissing (folder + "/tests"))
              ) names
            )
          )
        }/. $out
        cp ${workspace} $out/Cargo.toml
        cp ${craneLib.writeTOML "Cargo.lock" cargoLock} $out/Cargo.lock
      '';
      vendored = craneLib.vendorCargoDeps { cargoLockParsed = cargoLock; };
    };

  # A program that draws what Nix puts beside the others, such as the pictures for the start of a computer. Also one that writes
  # the sounds.
  drawing =
    pname:
    if assembled then
      artifacts.binaries.${pname}
    else
      let
        inherit (members.${pname}) folder;
        inherit (alone [ pname ] [ ]) source vendored;
      in
      craneLib.buildPackage {
        inherit pname;
        inherit (common) version strictDeps;
        # Crane takes the description from there. Without this it would read that in `src`, and whoever works out a system would have
        # to build something first. A computer without a network can't.
        cargoTomlContents = builtins.readFile (folder + "/Cargo.toml");
        src = source;
        cargoVendorDir = vendored;
        cargoArtifacts = null;
        # Not `--locked`: Cargo leaves out what only other crates want of the same packages. It has nothing else to take.
        cargoExtraArgs = "--offline";
        doCheck = false;
        meta = about // {
          description = members.${pname}.manifest.package.description;
          mainProgram = pname;
        };
      };

  # The menu with the versions, before one of them starts.
  bootMenu =
    (pkgs.callPackage ./boot-menu {
      inherit rust craneLib;
      inherit
        (alone
          [ "doma-boot-menu" "doma-splash" ]
          [
            ../crates/look/assets/look.toml
            ../crates/look/assets/fonts/tahoma.ttf
            ../crates/look/assets/fonts/tahomabd.ttf
            ../crates/look/assets/icons/16/warning.svg
            ../crates/look/assets/icons/32/doma.svg
            ../crates/look/assets/icons/64/doma.svg
          ]
        )
        source
        vendored
        ;
      inherit (common) version;
      meta = about;
    })
    // lib.optionalAttrs assembled {
      program = artifacts.binaries."doma-boot-menu.efi";
    };

  # What tests have inside of their virtual machines (`nix/tests/lib/default.nix`).
  inside =
    (build {
      pname = "doma-inside";
      wanted = [
        {
          package = "doma-inside";
          name = "doma-inside";
        }
      ];
      deps = devDeps;
      profile = "dev";
    }).overrideAttrs
      {
        postInstall = ''
          for name in ask-screen fill-folder hold-console look-at turn-into use-bluetooth use-tailscale; do ln -s doma-inside $out/bin/$name; done
        '';
      };
  # A page for a browser, and an app that asks to see a window, both for `nix/tests/third-party.nix`. They use nothing of Doma,
  # so all of its crates are empty here.
  page-and-call = craneLib.buildPackage (
    common
    // {
      pname = "doma-page-and-call";
      src = sourceWith [ ../services/portal/examples ] [ ];
      cargoArtifacts = devDeps;
      env.CARGO_PROFILE = "dev";
      cargoExtraArgs = "--locked --workspace --example page --example call";
      doCheck = false;
      doNotPostBuildInstallCargoBinaries = true;
      installPhaseCommand = ''
        install -Dt $out/bin target/debug/examples/{page,call}
      '';
    }
  );

  # Doma for a test, and what the test needs beside it.
  forTests = kind: parts: whole kind parts // { inherit inside page-and-call; };

  # What the programs look for at run time by a name and not by a path.
  opened = lib.makeLibraryPath [
    pkgs.libglvnd
    pkgs.libgbm
    pkgs.wayland
  ];

  about = {
    description = "The programs of Doma OS";
    homepage = "https://github.com/${import ./repository.nix}";
    license = lib.licenses.mit;
    platforms = lib.platforms.linux;
  };

  # The crates that nearly every program shares, compiled once. A program that doesn't use all of them can't start from
  # here, or it would be made again after a change to the others.
  releaseToolkit = libraries "toolkit" [ "doma-toolkit" ] releaseDeps;
  # A package override only changes members of this workspace. In particular,
  # the optimized dependency cache above is the ordinary Folder one. Apply the
  # very same overrides when building a library and a program that uses it.
  lighter = lib.optionalAttrs server {
    postPatch = ''
      cat >> Cargo.toml <<'EOF'

      ${lib.concatMapStringsSep "\n" (name: ''
        [profile.release.package."${name}"]
        opt-level = 1
      '') (lib.attrNames members)}
      EOF
    '';
  };
  libraries =
    name: names: deps:
    craneLib.mkCargoDerivation (
      common
      // lighter
      // {
        pname = "doma-release-${name}";
        src = sourceOf names;
        cargoArtifacts = deps;
        env.CARGO_PROFILE = "release";
        buildPhaseCargoCommand = "cargoWithProfile build --locked --workspace${leftOut} --lib";
        installCargoArtifactsMode = "use-symlink";
        dontFixup = true;
      }
    );

  # The ordinary apps whose next start can use the new program without replacing the desktop.
  # Explorer owns the desktop too. Its windows live in that process and follow the usual handover.
  ordinaryApps = [
    "doma-about"
    "doma-builds"
    "doma-calculator"
    "doma-events"
    "doma-mail"
    "doma-minesweeper"
    "doma-notepad"
    "doma-paint"
    "doma-printers"
    "doma-services"
    "doma-solitaire"
    "doma-viewer"
    "doma-snipping"
  ];
  cachedApps = ordinaryApps ++ [ "doma-explorer" ];
  # Reuse the same immutable artifacts on the next edit. No previous app source is in this cache.
  toolkitAndBus = libraries "toolkit-bus" [ "doma-toolkit" "doma-bus" ] releaseToolkit;
  dependencies =
    pname:
    let
      uses = withWhatTheyUse [ pname ];
      toolkit = lib.elem "doma-toolkit" uses;
      base = if toolkit then releaseToolkit else releaseDeps;
      shared = if toolkit && lib.elem "doma-bus" uses then toolkitAndBus else base;
      extra = lib.subtractLists (withWhatTheyUse [
        "doma-toolkit"
        "doma-bus"
      ]) (lib.remove pname uses);
    in
    if !folder then
      base
    else if lib.elem pname cachedApps && extra != [ ] then
      libraries "app-libraries" (lib.remove pname uses) shared
    else
      shared;

  build =
    {
      pname,
      # What to build, from `programs`.
      wanted,
      deps,
      profile,
      src ? sourceOf (lib.unique (map (program: program.package) wanted)),
      # Without what it has by default.
      alone ? false,
    }:
    craneLib.buildPackage (
      common
      // lighter
      // {
        inherit pname src;
        # As in `drawing`: nothing has to be built to work out a system.
        cargoTomlContents = builtins.readFile ../Cargo.toml;
        cargoArtifacts = deps;
        env.CARGO_PROFILE = profile;
        # With `--package`, Cargo would leave out what other crates want of the dependencies, and compile many of them again.
        # Stand-ins for tests and tools for developing are in the workspace, too, so the programs have to be named.
        cargoExtraArgs = lib.concatStringsSep " --bin " (
          [
            (
              if alone then
                "--locked --package ${pname} --no-default-features"
              else
                "--locked --workspace" + lib.optionalString (profile == "release") leftOut
            )
          ]
          ++ map (program: program.name) wanted
        );
        # `checks` runs the tests, with everything they need around them.
        doCheck = false;
        postFixup = ''
          if [ -e $out/bin/doma-compositor ]; then
            patchelf --add-rpath ${opened} $out/bin/doma-compositor
          fi
          # Linked by its exact name, which the linker of nixpkgs doesn't note down.
          if [ -e $out/bin/doma-check-password ]; then
            patchelf --add-rpath ${lib.getLib pkgs.pam}/lib $out/bin/doma-check-password
          fi
          # An app that brings its own glibc names it in LD_LIBRARY_PATH, and only DT_RPATH counts before that. See archives/runtime.sh.
          if [ -e $out/bin/doma-outside ]; then
            patchelf --force-rpath --set-rpath "$(patchelf --print-rpath $out/bin/doma-outside)" $out/bin/doma-outside
          fi
          # A library that is missing would only be noticed when somebody starts the program.
          for program in $out/bin/*; do
            if ${lib.getExe' pkgs.glibc.bin "ldd"} "$program" | grep "not found"; then
              echo "$program doesn't find these libraries." >&2
              exit 1
            fi
          done
        '';
        meta = about;
      }
    );

  # The programs together with what they need beside them. In `bin` there are links, so that a computer downloads only the
  # programs that have changed. A program finds its way back here through the link it was started with (crates/beside).
  whole =
    { extras }:
    parts:
    let
      version = if assembled then artifacts.version else common.version;
    in
    runCommand "doma-${version}"
      {
        inherit version;
        pname = "doma";
        meta = about;
      }
      (
        ''
          mkdir -p $out/bin $out/share/dbus-1/services
          for part in ${toString parts}; do
            ln -s $part/bin/* $out/bin/
          done
          cp -r ${share}/share/* --no-preserve=mode $out/share/
          # Fonts and pictures, which hardly ever change.
          rm -r $out/share/doma/look
          ln -s ${share}/share/doma/look $out/share/doma/look
          ln -s ${sounds} $out/share/doma/sounds
        ''
        + lib.optionalString folder ''
          # Same store inputs for everything except the ordinary apps, including their dependencies.
          ln -s ${folderBase} $out/share/doma/folder-base
        ''
        + lib.optionalString (assembled && artifacts.manifestFile != null) ''
          cp ${artifacts.manifestFile} $out/share/doma/archives.json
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

  # What Doma plays, as files. They are always the same, whatever else changes.
  sounds = runCommand "doma-sounds" { } ''
    ${lib.getExe (drawing "doma-tunes")} write $out
  '';

  # All apps there are, for Software and Search.
  catalog = import ./catalog (
    {
      inherit pkgs;
    }
    // lib.optionalAttrs assembled {
      program = drawing "doma-catalog";
      inherit runCommand;
    }
  );

  # Each package with programs, in a build of its own.
  released = lib.mapAttrs (
    pname: wanted:
    if assembled then
      let
        parts = map (bin: artifacts.binaries.${bin.name}) wanted;
      in
      if lib.length parts == 1 then
        lib.head parts
      else
        runCommand "doma-assemble-${pname}-package" { } ''
          mkdir -p "$out/bin"
          for part in ${toString parts}; do ln -s "$part"/bin/* "$out/bin/"; done
        ''
    else
      build {
        inherit pname wanted;
        deps = dependencies pname;
        profile = "release";
        alone = pname == "doma-picture-reader" && !heic;
      }
  ) (lib.groupBy (program: program.package) programs);

  # A local Folder keeps its compiled libraries alive through this link. On a
  # server the private store keeps those, and the laptop only needs to compare
  # identities when deciding whether to replace the desktop.
  baseHash = builtins.hashString "sha256" (builtins.unsafeDiscardStringContext baseInputs);
  folderBase =
    if assembled then
      # The guarded build needs no separate derivation for this plain hash.
      builtins.toFile "doma-folder-base" baseHash
    else
      pkgs.writeText "doma-folder-base" (if server then baseHash else baseInputs);
  baseInputs = lib.concatStringsSep "\n" (
    map toString (
      [
        share
        sounds
        catalog
        catalog.pictures
      ]
      ++ lib.attrValues (removeAttrs released ordinaryApps)
      ++ lib.optionals (!assembled) (map dependencies cachedApps)
    )
  );

  # What `sudo` loads into itself, see nix/modules/guard.nix. It is no program, so it isn't among the others.
  sudoGate =
    if assembled then
      artifacts.binaries."libdoma_sudo_gate.so"
    else
      craneLib.buildPackage (
        common
        // lighter
        // {
          pname = "doma-sudo-gate";
          src = sourceOf [ "doma-sudo-gate" ];
          # As in `drawing`: nothing has to be built to work out a system.
          cargoTomlContents = builtins.readFile ../Cargo.toml;
          cargoArtifacts = releaseDeps;
          env.CARGO_PROFILE = "release";
          cargoExtraArgs = "--locked --package doma-sudo-gate --lib";
          doCheck = false;
          installPhaseCommand = ''
            install -Dm555 -t $out/lib target/release/libdoma_sudo_gate.so
          '';
          meta = about;
        }
      );

  # Doma as it is installed.
  withPrograms = replacements: whole { extras = true; } (lib.attrValues (released // replacements));
  doma = withPrograms { };

  # What shows while the computer starts.
  splash = pkgs.callPackage ./splash {
    draw = drawing "doma-splash";
    inherit runCommand;
  };
  # For other apps: the font of the interface, that of code, and the pointers for those that don't ask the compositor.
  dress = runCommand "doma-dress" { } ''
    mkdir -p $out/share/fonts/truetype $out/share/icons/default
    cp ${../crates/look/assets/fonts}/{tahoma*,IBMPlexMono-*}.ttf $out/share/fonts/truetype/
    ${lib.getExe (drawing "doma-pointers")} $out/share/icons/doma
    printf '[Icon Theme]\nInherits=doma\n' > $out/share/icons/default/index.theme
  '';
in
{
  inherit
    craneLib
    rust
    common
    releaseDeps
    releaseToolkit
    devDeps
    testTools
    doma
    withPrograms
    bootMenu
    splash
    dress
    sudoGate
    onDemand
    artifacts
    ;

  artifactNames = lib.sort builtins.lessThan (
    map (p: p.name) programs
    ++ [
      "doma-catalog"
      "doma-pointers"
      "doma-splash"
      "doma-tunes"
      "libdoma_sudo_gate.so"
    ]
  );

  forFolder =
    heic:
    import ./package.nix {
      inherit
        pkgs
        crane
        lib
        heic
        ;
      folder = true;
    };

  forServer =
    heic:
    import ./package.nix {
      inherit
        pkgs
        crane
        lib
        heic
        ;
      folder = true;
      server = true;
    };

  # Enumerate even the separate outputs referenced through links. The two
  # computers evaluate this independently, without a profile or programs.json
  # on the server. Only the requesting computer makes the splash screen words.
  serverPrograms = [
    doma
    folderBase
    share
    sounds
    catalog
    catalog.pictures
    splash.theme
    splash.draw
    dress
    bootMenu.program
    sudoGate
  ]
  ++ lib.attrValues released;

  # The same, but for the part that reads photos of phones.
  without-heic =
    if assembled then
      throw "This set of Cargo programs includes HEIC support. It has no picture reader without HEIC."
    else
      (import ./package.nix {
        inherit pkgs crane lib;
        heic = false;
      }).doma;

  # Everything in a system that nobody but Doma offers ready-made (`nix/programs.sh`).
  finished = [
    doma
    splash.theme
    # Every computer draws its own name with it.
    splash.draw
    dress
    bootMenu.program
    sudoGate
  ];

  # A pinned test exercises exactly the programs to be installed. Only
  # unpinned development builds need the quick desktop made from this source.
  doma-quick =
    if assembled then
      doma // { inherit inside page-and-call; }
    else
      forTests { extras = true; } [
        (build {
          pname = "doma-quick";
          wanted = programs;
          deps = devDeps;
          profile = "dev";
        })
      ];
  # Only what the system itself needs for starting, signing in and kept folders.
  doma-system =
    let
      wanted = lib.filter (
        program:
        lib.elem program.package [
          "doma-activation-helper"
          "doma-firefox-look"
          "doma-folder-helper"
          "doma-guard-service"
          "doma-keys-service"
          "doma-question"
          "doma-radio-keeper"
          "doma-session-manager"
          "doma-start-words"
          "doma-starts"
        ]
      ) programs;
    in
    forTests { extras = false; } (
      if assembled then
        map (program: artifacts.binaries.${program.name}) wanted
      else
        [
          (build {
            pname = "doma-system";
            inherit wanted;
            deps = devDeps;
            profile = "dev";
          })
        ]
    );

  programs = released;

  # The tests in `nix/tests`, all in one program.
  vm-tests =
    (build {
      pname = "doma-vm-tests";
      wanted = [
        {
          package = "doma-machines";
          name = "doma-vm-tests";
        }
      ];
      deps = devDeps;
      profile = "dev";
    }).overrideAttrs
      {
        # A test that fails names the lines that led there.
        dontStrip = true;
      };

  # Calls everything of the installer that writes to a disk, for a test on disks that don't exist.
  virtual-disks = craneLib.buildPackage (
    common
    // {
      pname = "doma-virtual-disks";
      # And not every crate, or a new line in some test would make this anew.
      src = sourceWith [ ../crates/installer/examples ] [ "doma-installer" ];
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
        nativeBuildInputs = common.nativeBuildInputs ++ testTools ++ [ rust.clippy ];
        buildPhaseCargoCommand = ''
          cargoWithProfile test --locked --workspace --no-run
          cp -r /etc /build/etc
          chmod -R u+w /build/etc
          # Whoever builds has no shell, and the SSH server of a test lets nobody in without one.
          sed 's#/noshell$#/bin/sh#' /etc/passwd > /build/etc/passwd
          install -D ${bus} /build/etc/dbus-1/session.conf
          export DOMA_ROOM_TOOLS=${roomTools}/bin
          "$DOMA_ROOM_TOOLS/nix-store" --load-db < ${roomPaths}/registration
          ${ordinary} cargo test --profile dev --locked --workspace --no-fail-fast -- \
            ${lib.concatMapStringsSep " " (name: "--skip ${name}") refusedByNix}
        '';
        doInstallCargoArtifacts = false;
        installPhaseCommand = "touch $out";
      }
    );
  };
}
