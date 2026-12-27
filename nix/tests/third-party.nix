# Firefox, an older app and an app for calls on Doma's desktop (`crates/machines/src/tests/third_party.rs`).
#
# The page and the app for calls are `services/portal/examples`.
{
  pkgs,
  desktop,
  vm,
  ...
}:
let
  inherit (desktop) page-and-call;
in
{
  name = "doma-third-party";
  test = "third-party";
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        vm
        ./lib
      ];
      doma.package = lib.mkForce (
        import ./lib/seen.nix {
          inherit pkgs;
          doma = desktop;
        }
      );
      # Firefox takes more than all of Doma.
      virtualisation.memorySize = lib.mkForce 3072;
      environment.systemPackages = [
        pkgs.foot
        # What Firefox uses for its notifications, too.
        pkgs.libnotify
        pkgs.xterm
        (pkgs.makeDesktopItem {
          name = "call";
          desktopName = "Call";
          exec = "${page-and-call}/bin/call /home/amber/call";
        })
      ];
      programs.firefox = {
        enable = true;
        # Its own questions are none of Doma's business.
        policies = {
          DisableTelemetry = true;
          DontCheckDefaultBrowser = true;
          OverrideFirstRunPage = "";
          OverridePostUpdatePage = "";
          SkipTermsOfUse = true;
          PromptForDownloadLocation = true;
          Homepage = {
            URL = "http://localhost:8000";
            StartPage = "homepage";
          };
          Preferences = {
            "browser.aboutwelcome.enabled".Value = false;
            # It would lie on the page.
            "browser.download.alwaysOpenPanel".Value = false;
          };
        };
      };
      systemd.services.page = {
        wantedBy = [ "multi-user.target" ];
        serviceConfig.ExecStart = "${page-and-call}/bin/page /run/said";
      };
    };
}
