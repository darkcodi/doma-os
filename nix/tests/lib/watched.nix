# What a computer in a test has beside Doma: the shell of the test driver, a desktop that says what it shows, and the few
# programs that `boots.py` and `hands.py` use. Everything else is as on any other computer.
{ desktop }:
{ modulesPath, pkgs, ... }:
{
  imports = [
    ./default.nix
    (modulesPath + "/testing/test-instrumentation.nix")
  ];
  doma.package = import ./seen.nix {
    inherit pkgs;
    doma = desktop;
  };
  doma.previews = false;
}
