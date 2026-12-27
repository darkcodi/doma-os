# Apps for `app-set.nix`, as an overlay for nixpkgs.
_: pkgs:
let
  app =
    name: script:
    pkgs.runCommand name { } "mkdir -p $out/bin; echo ${name} > $out/bin/${name}\n${script}";
in
{
  first = app "first" "echo first > $out/bin/both; echo > $out/bin/.first-wrapped";
  second = app "second" ''
    echo second > $out/bin/both
    mkdir -p $out/share/dbus-1/services
    cd $out/share/dbus-1/services
    printf '[D-BUS Service]\nName=org.example.Second\nExec=/bin/true\n' > own.service
    printf '[D-BUS Service]\nName = org.freedesktop.Notifications\nExec=/bin/true\n' > other.service
  '';
  single = pkgs.writeText "single" "";
  insecure = (app "insecure-1" "").overrideAttrs { meta.knownVulnerabilities = [ "It is one." ]; };
  # With an output that has nothing for the set in it.
  manual =
    pkgs.runCommand "manual"
      {
        outputs = [
          "out"
          "man"
        ];
        meta.outputsToInstall = [
          "out"
          "man"
        ];
      }
      ''
        mkdir -p $out $man/share/man
      '';
  types = app "types" ''
    mkdir -p $out/share/mime/packages $out/share/applications
    cat > $out/share/mime/packages/types.xml << END
    <?xml version="1.0" encoding="UTF-8"?>
    <mime-info xmlns="http://www.freedesktop.org/standards/shared-mime-info">
      <mime-type type="application/x-doma-test"><comment>Test</comment><glob pattern="*.domatest"/></mime-type>
    </mime-info>
    END
    printf '[Desktop Entry]\nType=Application\nName=Types\nExec=types %%f\nMimeType=application/x-doma-test;\n' \
      > $out/share/applications/types.desktop
  '';
}
