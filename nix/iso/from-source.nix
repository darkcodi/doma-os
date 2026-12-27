# The offline image of the desktop in `folder`, made without a computer that runs Doma. It goes the way of its owner:
# `doma profile share` and the profile service add the reviewed profile to what Nix has built. The result is a folder with
# `doma.iso`.
#
# Nix can't be called inside a build. A stand-in answers with the image that was built beforehand, after it has compared the
# setups: what the service asks for has to be what that image was made from.
{
  inputs,
  pkgs,
  # Doma, with `fake`, its stand-ins for tests.
  desktop,
  # A folder with the profile, and setup.json, which is the same after Doma has read it.
  folder,
  # Where the folder is in the source, for messages.
  place,
  # What a test adds to the systems, and the build that brings the same to an installed one (`through` in ../lock.nix).
  modules ? [ ],
  through ? null,
  # Commands that fill the home folder, and more words for `doma profile share`.
  home ? "",
  words ? "",
}:
let
  inherit (pkgs) lib;

  live =
    (inputs.self.lib.fromFolderWith modules folder)
    .nixosConfigurations.installer.config.system.build.domaImage;

  lock = builtins.toFile "flake.lock" (
    import ../lock.nix {
      inherit lib;
      inherit (inputs) self;
      inherit through;
    }
  );

  nix = pkgs.writeShellScriptBin "nix" ''
    for word; do
      case "$word" in
        path:*'#nixosConfigurations.installer')
          folder=''${word#path:}
          ${pkgs.diffutils}/bin/diff -u <(${pkgs.jq}/bin/jq -S . ${folder}/setup.json) \
            <(${pkgs.jq}/bin/jq -S . "''${folder%%#*}/setup.json") >&2 ||
            { echo "error: ${place}/setup.json isn't what doma.toml beside it leads to" >&2; exit 1; }
          echo '{"plan":"${builtins.unsafeDiscardStringContext live.drvPath}","listed":null}'
          exit
          ;;
        '${builtins.unsafeDiscardStringContext live.drvPath}^out')
          echo '[{"outputs":{"out":"${live}"}}]'
          exit
          ;;
      esac
    done
    echo "error: not expected: $*" >&2
    exit 1
  '';

  bus = pkgs.writeText "session.conf" ''
    <busconfig>
      <type>session</type>
      <listen>unix:tmpdir=/tmp</listen>
      <auth>EXTERNAL</auth>
      <servicedir>${services}</servicedir>
      <policy context="default">
        <allow send_destination="*" eavesdrop="true"/>
        <allow eavesdrop="true"/>
        <allow own="*"/>
      </policy>
    </busconfig>
  '';
  services = pkgs.linkFarm "services" (
    lib.mapAttrsToList
      (name: command: {
        name = "${name}.service";
        path = pkgs.writeText name ''
          [D-BUS Service]
          Name=${name}
          Exec=${command}
        '';
      })
      {
        "os.doma.Profile" = "${desktop}/bin/doma-profile-service";
        # Its owner says yes. The stand-in only works where it is told that nobody real is there.
        "os.doma.Confirm" =
          "${pkgs.coreutils}/bin/env DOMA_SCREEN=image ${desktop.fake}/bin/doma-fake confirm";
      }
  );
in
pkgs.runCommand "doma-image-from-source"
  {
    nativeBuildInputs = [
      desktop
      pkgs.dbus
      pkgs.git
    ];
  }
  ''
    export HOME=$PWD/home XDG_RUNTIME_DIR=$PWD/run DOMA_NIX=${nix}/bin/nix
    mkdir -p $HOME/.config $out
    mkdir -m 700 $XDG_RUNTIME_DIR
    cp -r ${folder} $HOME/.config/doma
    chmod -R u+w $HOME
    rm $HOME/.config/doma/setup.json
    cp ${lock} $HOME/.config/doma/flake.lock
    ${home}
    dbus-run-session --config-file=${bus} -- \
      doma profile share --form image --mode offline --to $out/doma.iso ${words} --yes
    (cd $out && sha256sum --check doma.iso.sha256)
  ''
