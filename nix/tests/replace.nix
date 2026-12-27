# Another build of the desktop takes over while apps stay open (`crates/machines/src/tests/replace.rs`).
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  one = import ./lib/seen.nix {
    inherit pkgs;
    doma = desktop;
  };
  # The same programs at another place, which makes it another build. Two of them are files of their own: the session manager
  # and the app proxy take over from those of the first build while the session runs.
  two = pkgs.runCommand "doma-next" { } ''
    cp -r --no-preserve=ownership ${one} $out
    chmod -R u+w $out
    grep -rlZ --fixed-strings ${one} $out/share | xargs -0r sed -i "s|${one}|$out|g"
    for program in doma-session-manager doma-app-proxy; do
      cp --remove-destination "$(readlink -f ${one}/bin/$program)" $out/bin/$program
    done
  '';
in
{
  name = "doma-replace";
  test = "replace";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce one;
      environment.systemPackages = [
        pkgs.foot
        pkgs.wl-clipboard
      ];
      system.switch.enable = true;
      specialisation.next.configuration.doma.package = lib.mkOverride 40 two;
    };

  facts = { inherit one two; };
}
