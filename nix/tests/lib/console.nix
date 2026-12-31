# A greeter for a terminal, for tests about the system alone: the console of Doma's greeter has no text. `hands.rs` in
# `crates/machines` signs in there.
{ lib, pkgs, ... }:
{
  services.greetd.settings = {
    default_session.command = lib.mkForce "${pkgs.greetd}/bin/agreety --cmd /run/current-system/sw/bin/bash";
    terminal.vt = lib.mkOverride 40 1;
  };
  systemd.services."getty@tty1".enable = false;
}
