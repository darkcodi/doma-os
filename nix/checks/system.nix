# The system around Doma's programs, with networks and a password that only this machine can read
# (`crates/machines/src/tests/system.rs`).
{ vm, pkgs, ... }:
let
  # A password that is as awkward as passwords can be, and a key that only this machine has.
  wifi = " a\\b $HOME;c";
  secrets = pkgs.runCommand "secrets" { nativeBuildInputs = [ pkgs.age ]; } ''
    mkdir $out
    age-keygen -o $out/key
    printf %s ${pkgs.lib.escapeShellArg wifi} | age -r "$(age-keygen -y $out/key)" -o $out/home.age
  '';
in
{
  name = "doma-system";
  test = "system";
  nodes.machine =
    { lib, ... }:
    {
      imports = [ vm ];
      doma.setup = lib.mkForce (
        lib.importJSON ./setup.json
        // {
          wifi = [
            {
              name = "Home; sweet \\ home";
              password = "home";
            }
            { name = "Café"; }
            {
              name = "Office";
              password = "not-opened-yet";
            }
          ];
        }
      );
      doma.passwords = {
        list = {
          identity = "${secrets}/key";
          secrets.home = "home.age";
          locked = [ "not-opened-yet" ];
        };
        file = name: "${secrets}/${name}";
      };
      # A greeter for a terminal, so that this test is about the system alone. The console of Doma's greeter has no text.
      services.greetd.settings = {
        default_session.command = "${pkgs.greetd}/bin/agreety --cmd /run/current-system/sw/bin/bash";
        terminal.vt = lib.mkOverride 40 1;
      };
      systemd.services."getty@tty1".enable = false;
      environment.systemPackages = [
        pkgs.jq
        pkgs.libsecret
      ];
    };

  facts = { inherit wifi; };
}
