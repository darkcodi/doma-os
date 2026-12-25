# The offline image of the desktop in `drive`, made as its owner makes it: `doma profile share` and the profile service add
# the reviewed profile and an encrypted file to what Nix has built. The result is a folder with `doma.iso`.
#
# Nix can't be called inside a build. A stand-in answers with the image that was built beforehand, after it has compared the
# setups: what the service asks for has to be what that image was made from.
{
  inputs,
  pkgs,
  desktop,
  # Opens the file that goes along.
  passphrase,
}:
let
  inherit (pkgs) lib;

  live =
    (inputs.self.lib.fromFolderWith [
      (import ./watched.nix { inherit desktop; })
      (
        { options, ... }:
        {
          # Three times the speed for a little more space.
          config = lib.optionalAttrs (options ? isoImage) {
            isoImage.squashfsCompression = "zstd -Xcompression-level 3";
          };
        }
      )
    ] ./drive).nixosConfigurations.installer.config.system.build.domaImage;

  lock = builtins.toFile "flake.lock" (
    import ../../lock.nix {
      inherit lib;
      inherit (inputs) self;
      through = "nix/tests/lib/build-for-a-drive";
    }
  );

  nix = pkgs.writeShellScriptBin "nix" ''
    for word; do
      case "$word" in
        path:*'#nixosConfigurations.installer.config.system.build.domaImage.drvPath')
          folder=''${word#path:}
          ${pkgs.diffutils}/bin/diff -u <(${pkgs.jq}/bin/jq -S . ${./drive/setup.json}) \
            <(${pkgs.jq}/bin/jq -S . "''${folder%%#*}/setup.json") >&2 ||
            { echo "error: nix/tests/lib/drive/setup.json isn't what doma.toml beside it leads to" >&2; exit 1; }
          echo '"${builtins.unsafeDiscardStringContext live.drvPath}"'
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
  python = pkgs.python3.withPackages (packages: [ packages.dbus-next ]);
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
        "os.doma.Confirm" = "${python}/bin/python3 ${./drive/confirm.py}";
      }
  );
in
pkgs.runCommand "doma-image-for-a-test"
  {
    nativeBuildInputs = [
      desktop
      pkgs.dbus
      pkgs.git
    ];
  }
  ''
    export HOME=$PWD/home XDG_RUNTIME_DIR=$PWD/run DOMA_NIX=${nix}/bin/nix
    mkdir -p $HOME/.config/doma/assets $HOME/Documents $out
    mkdir -m 700 $XDG_RUNTIME_DIR
    cp ${./drive/doma.toml} $HOME/.config/doma/doma.toml
    cp ${./drive/assets/two-colors.png} $HOME/.config/doma/assets/two-colors.png
    cp ${lock} $HOME/.config/doma/flake.lock
    chmod -R u+w $HOME
    echo "save often" > $HOME/Documents/tips.txt
    echo "a letter only for me" > $HOME/Documents/private.txt
    echo ${lib.escapeShellArg passphrase} > passphrase
    dbus-run-session --config-file=${bus} -- doma profile share --form image --mode offline --to $out/doma.iso \
      --extra $HOME/Documents/private.txt --passphrase $PWD/passphrase --yes
    (cd $out && sha256sum --check doma.iso.sha256)
  ''
