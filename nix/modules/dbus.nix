# NixOS registers both the system path and the packages behind it. The session bus also reads the system path first
# through XDG_DATA_DIRS. Give makeDBusConf the same folders in the same order, with only repeated links left out.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  # Doma starts the user bus with the profiles from PAM. An environment.d override that replaces XDG_DATA_DIRS
  # must keep /run/current-system/sw/share to find those services as well as the system applications.
  fromSession =
    lib.elem "/run/current-system/sw" config.environment.profiles
    && lib.elem "/share" (config.environment.profileRelativeSessionVariables.XDG_DATA_DIRS or [ ]);
  directories =
    packages:
    let
      tree = pkgs.runCommand "doma-bus-directories" { inherit packages; } ''
        # A different file with the same name is a real conflict. Leave it for the bus to report.
        declare -A seen
        mkdir -p "$out"
        shopt -s nullglob dotglob
        services() {
          local folder=$1 dest=$2 file name target key
          for file in "$folder"/*.service; do
            name="''${file##*/}"
            if target=$(readlink -e "$file"); then
              key="$name:$target"
              if [[ -v seen[$key] ]]; then continue; fi
              seen[$key]=1
            fi
            if [ -n "$dest" ]; then
              mkdir -p "$dest"
              ln -s "$file" "$dest/$name"
            fi
          done
        }
        for kind in services system-services; do
          seen=()
          ${lib.optionalString fromSession ''
            if [ "$kind" = services ]; then
              services ${config.system.path}/share/dbus-1/services ""
            fi
          ''}
          i=0
          for package in $packages; do
            dir=share/dbus-1/$kind
            services "$package/$dir" "$out/$i/$dir"
            i=$((i+1))
          done
        done

        # Policy is independent of activation. Keep every include, including both locations within each package.
        i=0
        for package in $packages; do
          for dir in {etc,share}/dbus-1/{system,session}.d; do
            if [ -d "$package/$dir" ]; then
              mkdir -p "$out/$i/$(dirname "$dir")"
              ln -s "$package/$dir" "$out/$i/$dir"
            fi
          done
          i=$((i+1))
        done
      '';
    in
    lib.imap0 (i: _: "${tree}/${toString i}") packages;
in
{
  options.services.dbus.packages = lib.mkOption { apply = directories; };
}
