# Makes the set of apps: one folder of links with everything that the apps of a profile bring, beside the system and not in it.
#
# Each system has a file `doma/make-apps.nix` (`../modules/apps.nix`) that calls this for its own nixpkgs, and the profile
# service evaluates that. It takes no profile, no lock file and no network. The set depends on nothing but the arguments and
# this folder, so the same apps lead to the same set on every computer.
{
  # The source of nixpkgs, as a path.
  nixpkgs,
  platform,
  # The names of the apps that need a part of the system: a copy of `crates/profile/src/needs-system.txt`.
  needsSystem,
  # Settings for nixpkgs, and files with overlays. They are always given: otherwise nixpkgs would take those that are in the
  # owner's `~/.config/nixpkgs`.
  config,
  overlays,
}:
let
  pkgs = import nixpkgs {
    localSystem = platform;
    inherit config;
    overlays = map import overlays;
  };
  inherit (pkgs) lib;
  inherit (import ./apps.nix { inherit lib; }) findApp;
  throughSystem = import ./needs-system.nix {
    inherit lib;
    list = needsSystem;
  };

  # Everything that a set takes from a package: its outputs, and which one wins if two apps have the same file. `context` is
  # what Nix knows about where a path comes from.
  partOf =
    package:
    let
      # The same choice as in `buildEnv`.
      outputs =
        if package.outputSpecified or false || package.meta.outputsToInstall or null == null then
          [ package ]
        else
          map (output: package.${output}) package.meta.outputsToInstall;
    in
    {
      priority = package.meta.priority or lib.meta.defaultPriority;
      outputs = map (output: {
        path = builtins.unsafeDiscardStringContext "${output}";
        context = builtins.getContext "${output}";
      }) outputs;
    };
  pathsOf = part: map (output: builtins.appendContext output.path output.context) part.outputs;

  # What a set says about its apps, if it is from the same packages. Nix may have cleared away where one comes from. Such an app
  # is worked out again.
  from = builtins.unsafeDiscardStringContext (
    toString (
      [
        nixpkgs
        platform
        (builtins.toJSON config)
      ]
      ++ overlays
    )
  );
  partsIn =
    set:
    let
      file = "${set}/doma/parts.json";
      read = builtins.fromJSON (builtins.unsafeDiscardStringContext (builtins.readFile file));
      isThere =
        part: lib.all (output: lib.all builtins.pathExists (lib.attrNames output.context)) part.outputs;
    in
    if set == "" || !builtins.pathExists file || read.from != from then
      { }
    else
      lib.filterAttrs (_: isThere) read.apps;
in
{
  # The names of all apps of a profile, as a JSON list. None of them becomes code. Those that need a part of the system are
  # only noted.
  apps ? "[]",
  # A set that has been made before, as a path. Working out an app takes most of the time, and what is in there needn't be
  # worked out again. The result is the same with and without it.
  known ? "",
}:
let
  names = lib.mapAttrs (_: lib.sort lib.lessThan) (
    let
      split = lib.partition throughSystem (lib.unique (builtins.fromJSON apps));
    in
    {
      apps = split.wrong;
      in-system = split.right;
    }
  );
  before = partsIn known;
  parts = lib.genAttrs names.apps (name: before.${name} or (partOf (findApp pkgs name)));
  inOrder = map (name: parts.${name}) names.apps;
in
pkgs.buildEnv {
  name = "doma-apps";
  # Something that answers what `buildEnv` asks a package.
  paths = map (
    part:
    let
      outputs = lib.imap0 (number: path: lib.nameValuePair (toString number) path) (pathsOf part);
    in
    lib.listToAttrs outputs
    // {
      meta = {
        inherit (part) priority;
        outputsToInstall = map (output: output.name) outputs;
      };
    }
  ) inOrder;
  pathsToLink = import ./folders.nix;
  # Two apps with the same file are no reason to have neither, and one that is a single file is none to have no other.
  ignoreCollisions = true;
  ignoreSingleFileOutputs = true;
  passthru = { inherit names; };
  derivationArgs = {
    names = builtins.toJSON names;
    # Everything that it is put together from, also what none of its links leads to, such as manuals. The next set needs all
    # of it, and has to find it without a network.
    parts = lib.concatMap pathsOf inOrder;
    known = builtins.toJSON {
      inherit from;
      apps = parts;
    };
  };
  postBuild = ''
    # Programs behind a wrapper aren't for anybody.
    find $out/bin -maxdepth 1 \( -name ".*-wrapped" -o -name ".*-wrapped_*" \) -type l -delete

    if [ -d $out/share/mime/packages ] && [ -n "$(ls -A $out/share/mime/packages)" ]; then
      XDG_DATA_DIRS=$out/share PKGSYSTEM_ENABLE_FSYNC=0 \
        ${pkgs.buildPackages.shared-mime-info}/bin/update-mime-database -V $out/share/mime > /dev/null
    fi
    ${pkgs.buildPackages.desktop-file-utils}/bin/update-desktop-database $out/share/applications

    # An app that brings a program for one of these names would be asked instead of Doma: this folder comes before the system's
    # in XDG_DATA_DIRS, and the bus takes the first file that it finds for a name. The folder only stays if something is in it,
    # because that says whether the bus has to read its files again.
    for service in $out/share/dbus-1/services/*; do
      if [ -e "$service" ] && grep -qE "^Name[[:space:]]*=[[:space:]]*(${
        lib.concatMapStringsSep "|" lib.escapeRegex (import ./bus-names.nix)
      })[[:space:]]*$" "$service"; then
        rm "$service"
        continue
      fi
      # The bus would start all others itself, outside of their rooms, and an app can ask for its own name. So Doma opens the app.
      if [ -e "$service" ]; then
        package=$(readlink "$service")
        package=''${package%/share/dbus-1/services/*}
        name=$(sed -nE 's/^Name[[:space:]]*=[[:space:]]*([A-Za-z0-9_.-]+)[[:space:]]*$/\1/p' "$service" | head -n 1)
        rm "$service"
        [ -n "$name" ] || continue
        app=$name
        if [ ! -e "$package/share/applications/$name.desktop" ]; then
          for file in "$package"/share/applications/*.desktop; do
            [ ! -e "$file" ] || app=$(basename "$file" .desktop)
            break
          done
        fi
        printf '[D-BUS Service]\nName=%s\nExec=/run/current-system/sw/bin/doma-room open %s\n' "$name" "$app" > "$service"
      fi
    done
    rmdir --ignore-fail-on-non-empty $out/share/dbus-1/services

    mkdir $out/doma
    printf '%s\n' "$names" > $out/doma/apps.json
    printf '%s\n' "$known" > $out/doma/parts.json
    for part in "''${parts[@]}"; do
      echo "$part"
    done > $out/doma/parts
  '';
}
