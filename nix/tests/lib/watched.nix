# What a computer in a test has beside Doma: the shell of the test driver, a desktop that says what it shows, and the few
# programs that `boots.rs` and `hands.rs` use. Everything else is as on any other computer.
{ desktop }:
{
  lib,
  modulesPath,
  pkgs,
  ...
}:
{
  imports = [
    ./default.nix
    (modulesPath + "/testing/test-instrumentation.nix")
  ];
  _module.args = { inherit (desktop) inside; };
  doma.package = import ./seen.nix {
    inherit pkgs;
    doma = desktop;
  };
  doma.previews = false;
  # As on any other computer. The test driver wants every message of the kernel on the display as well, and those push the
  # question for the passphrase off it. They are in the log of the test anyway.
  boot.consoleLogLevel = lib.mkForce 4;
}
