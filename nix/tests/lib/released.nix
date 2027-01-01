# A release of Doma as people have it, for a test. Its modules come from its source, and its programs are the finished ones
# that every computer downloads (docs/ARCHITECTURE.md, "Finished programs"). Nothing of it is compiled.
#
# From 0.3.0 on, that is the complete list in `nix/archives.json`, and the release puts its archives together by itself. The rest
# of this file is for a release from before that.
#
# In the store, a program is under a name that only its own plan leads to, and that plan would compile it. So each program is
# downloaded by the hash that `nix/programs.json` of the release has for it, and gets another place. What it says about its own
# place, and about those of the others, is changed to that. Everything else in it stays as it is.
{
  # The flake of the release.
  release,
  manifestFile ?
    if builtins.pathExists "${release}/nix/archives.json" then "${release}/nix/archives.json" else null,
}:
let
  system = "x86_64-linux";
  inherit (release.inputs.nixpkgs) lib;
  pkgs = release.inputs.nixpkgs.legacyPackages.${system};
  crane = release.inputs.crane.outPath;

  cargoVersion = (lib.importTOML "${release}/Cargo.toml").workspace.package.version;
  listed = (lib.importJSON "${release}/nix/programs.json").${system};
  from = "https://github.com/${import "${release}/nix/repository.nix"}/releases/download/programs-releases";

  # `/nix/store/<hash>-<name>`
  hashOf = path: lib.substring 11 32 path;
  nameOf = path: lib.substring 44 (-1) path;

  download =
    path: known:
    pkgs.runCommand "${nameOf path}-as-released"
      {
        outputHashMode = "recursive";
        outputHash = known.narHash;
        # What it names isn't here yet.
        __structuredAttrs = true;
        unsafeDiscardReferences.out = true;
        nativeBuildInputs = [
          pkgs.curl
          pkgs.nix
          pkgs.zstd
        ];
        env.SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
        impureEnvVars = lib.fetchers.proxyImpureEnvVars;
      }
      ''
        get() { curl --silent --show-error --fail --location --retry 5 --retry-all-errors --output "$2" "${from}/$1"; }
        get ${hashOf path}.narinfo info
        get "$(sed -n 's/^URL: //p' info)" program
        zstd --decompress --stdout program | NIX_STATE_DIR=$PWD/nix nix-store --restore $out
      '';

  # With another hash wherever the name of one of these paths is.
  move =
    path: others:
    pkgs.runCommand (nameOf path)
      {
        # What the programs are linked with. Each keeps those that it uses.
        libraries = map lib.getLib (
          made.common.buildInputs
          ++ [
            pkgs.libglvnd
            pkgs.stdenv.cc.cc
            pkgs.stdenv.cc.libc
          ]
        );
        others = lib.concatStrings (
          lib.mapAttrsToList (old: new: "s/${hashOf old}/${hashOf "${new}"}/g\n") others
        );
        passAsFile = [ "others" ];
      }
      ''
        cp -r --no-preserve=ownership ${download path listed.${path}} $out
        chmod -R u+w $out
        own=$(basename $out)
        { cat $othersPath; echo "s/${hashOf path}/''${own:0:32}/g"; } > names
        export LC_ALL=C
        sed 's#^s/\([^/]*\)/.*#\1#' names > old
        { grep -rlZF -f old $out || true; } | xargs -0r sed -i -f names
        find $out -type l | while read -r link; do
          leads=$(readlink "$link")
          now=$(sed -f names <<< "$leads")
          [ "$now" = "$leads" ] || ln -sfn "$now" "$link"
        done
        # A library that isn't above, or a program that is missing.
        { find $out -type l -printf '%l\n'; grep -rahoE '/nix/store/[0-9a-df-np-sv-z]{32}-[-+._?=0-9a-zA-Z]+' $out || true; } |
          { grep -oE '^/nix/store/[^/]+' || true; } | sort -u | while read -r named; do
          [ "$named" = $out ] || [ -e "$named" ] || { echo "${nameOf path} needs $named" >&2; exit 1; }
        done
      '';

  # Published store names still have the Cargo version of the checked base.
  whole = "doma-${cargoVersion}";
  isWhole = path: _: nameOf path == whole;
  wholePath = lib.head (lib.attrNames (lib.filterAttrs isWhole listed));
  # By their paths in the release. Only the folder with all of them names others.
  parts = lib.mapAttrs (path: _: move path { }) (
    lib.filterAttrs (path: known: !isWhole path known) listed
  );
  moved = lib.mapAttrs' (path: part: lib.nameValuePair (nameOf path) part) parts // {
    ${whole} = move wholePath parts;
  };

  # What the release would compile, for everything around it.
  current = import "${release}/nix/package.nix" { inherit pkgs crane; };
  complete = manifestFile != null && (lib.importJSON manifestFile).format == 2;
  patched = manifestFile != null && !complete;
  made =
    if manifestFile != null then
      import "${release}/nix/archives" {
        inherit
          current
          pkgs
          crane
          listed
          manifestFile
          ;
      }
    else
      current;
  build =
    if complete then
      made
    else
      made
      // {
        # Use the very same archives and runtime checks as the installed release.
        # Only the paths of its downloaded base have changed.
        doma =
          if patched then
            assert builtins.unsafeDiscardStringContext made.doma.archiveBase.outPath == wholePath;
            made.doma.override { base = moved.${whole}; }
          else
            moved.${whole};
        dress = moved.doma-dress;
        splash = made.splash.override { draw = moved."doma-splash-${cargoVersion}"; } // {
          theme = moved.doma-splash;
        };
        bootMenu = made.bootMenu // {
          program = moved."doma-boot-menu-${cargoVersion}";
        };
      };
  # The hands of the test aren't a part of Doma, so they come from this source.
  inherit ((import ../../package.nix { inherit pkgs crane; }).doma-quick) inside;
  doma = build.doma // {
    inherit inside;
  };
in
{
  inherit doma;
  version = if manifestFile != null then build.doma.version else cargoVersion;

  # For a computer in a test, like `in-a-test.nix`.
  modules = [
    (import "${release}/nix/tests/lib/in-a-test.nix" { desktop = doma; })
    {
      doma.build = lib.mkForce build;
      # The observed desktop wraps the release package. Keep its base for
      # offline evaluation when the test switches back to this version.
      doma.sources = lib.optional patched made.archiveSource;
      system.extraDependencies = lib.optional patched build.doma.archiveBase;
    }
  ];
}
