# Passwords for services. They are encrypted in the profile and in the Nix store, and agenix opens them when the system
# starts, with the key that only this computer has.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) passwords setup;
  known = if passwords == null then { } else passwords.list.secrets;

  networks = lib.imap1 (number: network: network // { inherit number; }) setup.wifi;
  # A password that this computer can't open yet is no reason to do without the others.
  usable = lib.filter (
    network: network.password or null == null || known ? ${network.password}
  ) networks;

  # As NetworkManager writes a text to a file.
  escaped = lib.replaceStrings [ "\\" "\n" "\t" "\r" ] [ "\\\\" "\\n" "\\t" "\\r" ];
  # Without the password, because this ends up where everyone can read it.
  connection =
    network:
    pkgs.writeText "doma-wifi-${toString network.number}" ''
      [connection]
      id=${escaped network.name}
      uuid=${uuid network.name}
      type=wifi

      [wifi]
      mode=infrastructure
      ssid=${escaped (lib.replaceStrings [ ";" ] [ "\\;" ] network.name)}

      [ipv4]
      method=auto

      [ipv6]
      method=auto
    '';
  # The same network is the same connection after every change.
  uuid =
    name:
    let
      hash = builtins.hashString "sha256" "doma wifi ${name}";
      part = from: length: lib.substring from length hash;
    in
    "${part 0 8}-${part 8 4}-8${part 13 3}-8${part 17 3}-${part 20 12}";
in
{
  config = lib.mkMerge [
    (lib.mkIf (passwords != null) {
      age.identityPaths = [ passwords.list.identity ];
      age.secrets = lib.mapAttrs (_: file: { file = passwords.file file; }) passwords.list.secrets;
    })

    (lib.mkIf (usable != [ ]) {
      # NetworkManager reads this folder as well as its own, and never writes there. A clean root has none.
      systemd.services.doma-wifi = {
        description = "Knows the Wi-Fi networks of the profile";
        wantedBy = [ "multi-user.target" ];
        before = [ "NetworkManager.service" ];
        # A new password is a new file.
        restartTriggers = map passwords.file (lib.attrValues known);
        serviceConfig = {
          Type = "oneshot";
          RemainAfterExit = true;
          UMask = "0077";
        };
        script = ''
          folder=/run/NetworkManager/system-connections
          mkdir -p "$folder"
          rm -f "$folder"/doma-*.nmconnection
          ${lib.concatMapStrings (
            network:
            let
              file = ''"$folder/doma-${toString network.number}.nmconnection"'';
            in
            ''
              cat ${connection network} > ${file}
            ''
            + lib.optionalString (network.password or null != null) ''
              if password=$(<${lib.escapeShellArg "/run/agenix/${network.password}"}); then
                # A backslash has a meaning in this file, and so has a space at the beginning.
                password=''${password//\\/\\\\}
                case $password in " "*) password="\\s''${password# }" ;; esac
                printf '\n[wifi-security]\nkey-mgmt=wpa-psk\npsk=%s\n' "$password" >> ${file}
              else
                rm ${file}
              fi
            ''
          ) usable}
          if ${lib.getExe' config.systemd.package "systemctl"} --quiet is-active NetworkManager.service; then
            ${lib.getExe' pkgs.networkmanager "nmcli"} connection reload
          fi
        '';
      };
    })
  ];
}
