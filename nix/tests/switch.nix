# Installing apps on a computer that builds and switches by itself (`crates/machines/src/tests/switch.rs`).
{
  inputs,
  pkgs,
  desktop,
  ...
}:
let
  # Beside these, one more app has to come as quickly as if it were the only one. They bring what sets are put together from:
  # menu entries, icons, file types and settings.
  others = [
    "bat"
    "btop"
    "evince"
    "fd"
    "galculator"
    "gnome-calculator"
    "gnome-characters"
    "gnome-clocks"
    "gnome-text-editor"
    "htop"
    "jq"
    "mc"
    "ncdu"
    "nnn"
    "ripgrep"
    "ristretto"
    "tree"
    "viewnior"
    "zathura"
  ];
in
{
  name = "doma-switch";
  test = "switch";
  nodes.machine = {
    imports = [
      (import ./lib/installed.nix {
        inherit inputs pkgs desktop;
        apps = [
          "foot"
          "tailscale"
        ]
        ++ others;
      })
    ];
    # A cable that nobody answers on keeps NetworkManager busy for minutes, and Tailscale waits for the network.
    virtualisation.vlans = [ ];
  };
  facts =
    { nodes }:
    {
      first = nodes.machine.system.build.installed;
      inherit others;
    };
}
