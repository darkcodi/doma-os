# A desktop that tells a test what is on it (`seen.nix`), on a computer where the guard and Doma Keys still know Doma's own parts. The
# compositor believes only parts of the installed system, and has to find itself there first. `seen.nix` puts another program in its place, so
# the real one goes before that.
{ desktop }:
{ lib, pkgs, ... }:
{
  imports = [ ./. ];
  doma.package = lib.mkForce (
    import ./seen.nix {
      inherit pkgs;
      doma = desktop;
    }
  );
  environment.systemPackages = [
    (lib.hiPrio (
      pkgs.runCommand "real-compositor" { } ''
        mkdir -p $out/bin
        ln -s ${desktop}/bin/doma-compositor $out/bin/
      ''
    ))
  ];
}
