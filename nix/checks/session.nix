# All of Doma's programs on a real system, with a greeter for a terminal (`crates/machines/src/tests/session.rs`).
{
  vm,
  desktop,
  lib,
  ...
}:
{
  name = "doma-session";
  test = "session";
  nodes.machine =
    { pkgs, ... }:
    {
      imports = [ vm ];
      doma.package = lib.mkForce desktop;
      environment.systemPackages = [ pkgs.foot ];
      services.greetd.settings.default_session.command =
        lib.mkForce "${pkgs.greetd}/bin/agreety --cmd /run/current-system/sw/bin/bash";
    };
}
