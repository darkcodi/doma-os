# Whether the order in which a computer starts has a circle in it. systemd would leave out one of the units then, and that can
# be the greeter. So it reads the units of a whole system here. Doma's own programs don't have to be there for that.
{ pkgs, fromFolderWith }:
let
  system = fromFolderWith [
    (
      { lib, ... }:
      {
        doma.package = lib.mkForce (
          pkgs.runCommand "doma-without-programs" { } ''
            mkdir -p $out/bin
            for program in activation-helper clipboard firefox-look folder-helper profile-service radio-keeper \
              session-manager start-words; do
              ln -s ${pkgs.coreutils}/bin/true $out/bin/doma-$program
            done
          ''
        );
      }
    )
  ] ./folders/amber;
  inherit (system.nixosConfigurations.doma) config;
in
pkgs.runCommand "doma-units" { nativeBuildInputs = [ pkgs.bubblewrap ]; } ''
  look() { # more folders with units
    # systemd wants folders that aren't there where Nix builds.
    bwrap --ro-bind /nix /nix --ro-bind /etc /etc --proc /proc --dev /dev --tmpfs /run --tmpfs /tmp --tmpfs /var \
      --bind $PWD $PWD \
      --setenv SYSTEMD_UNIT_PATH $1${config.environment.etc."systemd/system".source} \
      ${config.systemd.package}/bin/systemd-analyze verify --man=no graphical.target boot-complete.target 2>&1 || true
  }
  look "" | tee found
  if grep "ordering cycle" found; then exit 1; fi

  # It has looked at the greeter and at what comes before it, or this wouldn't be found.
  mkdir -p wrong/doma-arrival.service.d
  printf '[Unit]\nAfter=greetd.service\n' > wrong/doma-arrival.service.d/wrong.conf
  look $PWD/wrong: | tee found
  grep "ordering cycle.*greetd.service" found
  touch $out
''
