# The two bus configurations of a Doma system with just a few service files.
{ pkgs, fromFolderWith }:
let
  package = pkgs.runCommand "bus-package" { } ''
    for kind in services system-services; do
      dir=$out/share/dbus-1/$kind
      mkdir -p "$dir"
      printf '[D-BUS Service]\nName=os.doma.Test\nExec=/first\n' > "$dir/os.doma.Test.service"
      touch "$dir/unique.service"
    done
    mkdir -p $out/etc/dbus-1/system.d $out/share/dbus-1/session.d
  '';
  path = pkgs.runCommand "bus-system-path" { } ''
    for kind in services system-services; do
      dir=$out/share/dbus-1/$kind
      mkdir -p "$dir"
      ln -s ${package}/share/dbus-1/$kind/os.doma.Test.service "$dir"
      touch "$dir/path-only.service"
    done
  '';
  other = pkgs.runCommand "bus-other" { } ''
    for kind in services system-services; do
      dir=$out/share/dbus-1/$kind
      mkdir -p "$dir"
      printf '[D-BUS Service]\nName=os.doma.Test\nExec=/other\n' > "$dir/os.doma.Test.service"
    done
  '';
  system = fromFolderWith [
    ({ lib, ... }: {
      system.path = lib.mkForce path;
      services.dbus.packages = lib.mkForce [
        path
        package
        other
      ];
    })
  ] ./folders/amber;
  inherit (system.nixosConfigurations.doma) config;
  conf = config.environment.etc."dbus-1".source;
in
pkgs.runCommand "doma-dbus" { } ''
  grep -q '<standard_session_servicedirs' ${conf}/session.conf
  for bus in session system; do
    file=${conf}/$bus.conf
    mapfile -t dirs < <(grep -o '<servicedir>[^<]*' "$file" | cut -d '>' -f2)
    if [ "$bus" = session ]; then
      dirs=(${path}/share/dbus-1/services "''${dirs[@]}")
    fi
    for dir in "''${dirs[@]}"; do
      for service in "$dir"/*.service; do
        if [ -f "$service" ]; then readlink -f "$service"; fi
      done
    done > found
    kind="''${dir##*/}"
    cat > expected <<END
  ${package}/share/dbus-1/$kind/os.doma.Test.service
  ${path}/share/dbus-1/$kind/path-only.service
  ${package}/share/dbus-1/$kind/unique.service
  ${other}/share/dbus-1/$kind/os.doma.Test.service
  END
    diff -u expected found
    grep -o '<includedir>[^<]*' "$file" | cut -d '>' -f2 | while read -r dir; do
      if [ -d "$dir" ]; then readlink -f "$dir"; fi
    done | grep -Fx "${package}/$([ "$bus" = system ] && echo etc || echo share)/dbus-1/$bus.d"
  done
  touch $out
''
