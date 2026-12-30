# A small NixOS with the real greetd, PAM, dbus-broker and sshd, and none of the rest of Doma. It is built in seconds, because
# only the programs of this crate are compiled, and that by Cargo.
#
#   mkdir -p programs/bin out; cp target/release/doma-keys-{service,sign-in,bus} programs/bin/
#   nix build --impure -f services/keys/trial/machine.nix --argstr programs "$PWD/programs" --argstr nixpkgs NIXPKGS -o vm
#   cp services/keys/trial/passwords/* out/     # What it does, one file for each start. Also: update, broken, hostile
#   services/keys/trial/run.sh 400; cat out/said
#
# `box` has what runs real apps against the Secret Service of oo7 (in-bus.sh) or of this crate (in-keys.sh), without a network
# and with a home folder of its own. It expects the apps as links beside it: app-chromium, app-vscodium and so on.
{
  programs,
  nixpkgs ? (builtins.getFlake (toString ../../..)).inputs.nixpkgs.outPath,
}:
let
  put = builtins.path {
    path = programs;
    name = "keys-programs";
  };
in
(import "${nixpkgs}/nixos" {
  configuration =
    {
      config,
      lib,
      pkgs,
      modulesPath,
      ...
    }:
    {
      imports = [
        "${modulesPath}/virtualisation/qemu-vm.nix"
        ./keys.nix
      ];
      trial = {
        programs = put;
        owner = "amber";
      };
      networking.hostName = "trial";
      system.stateVersion = "26.11";
      virtualisation = {
        graphics = false;
        memorySize = 1536;
        cores = 2;
        diskSize = 2048;
      };
      boot.kernelParams = [ "quiet" ];
      documentation.enable = false;
      services.dbus.implementation = "broker";
      # Doma as it is today, and a new one that has forgotten about oo7.
      specialisation.before.configuration = {
        trial.enable = false;
        trial.carryOver = false;
        services.oo7.enable = true;
        systemd.user.services.oo7-daemon.serviceConfig.ExecStart = [
          ""
          "${pkgs.oo7-server}/libexec/oo7-daemon"
        ];
        security.wrappers.oo7-daemon.enable = false;
        security.pam.services.passwd.oo7.enable = true;
        security.pam.services.passwd.rules.password.unix.control = lib.mkForce "requisite";
        security.pam.services.passwd.rules.password.unix.settings.minlen = 1;
      };
      specialisation.forgets.configuration.trial.carryOver = false;
      users.users.root.password = "root";
      users.users.amber = {
        isNormalUser = true;
        uid = 1000;
        extraGroups = [ "wheel" ];
        initialPassword = "amber";
      };
      security.sudo.wheelNeedsPassword = false;
      services.openssh.enable = true;
      environment.systemPackages = with pkgs; [
        libsecret
        socat
        jq
        dbus
        gh
        strace
      ];
      # A program with the rights of the owner that isn't secret-tool.
      environment.etc."trial/other-tool".source = "${
        pkgs.runCommand "other" { } ''
          install -D ${lib.getExe' pkgs.libsecret "secret-tool"} $out/bin/other-tool
        ''
      }/bin/other-tool";
      environment.etc."trial/session".source = pkgs.writeShellScript "session" ''
        PATH=/run/current-system/sw/bin; date +%s.%N > /tmp/session.new; mv /tmp/session.new /tmp/session; exec sleep infinity
      '';
      # Types what the trial has written down, as Doma's greeter does it.
      services.greetd = {
        enable = true;
        restart = false;
        settings.default_session.command = "${pkgs.writeShellScript "greeter" (
          builtins.readFile ./greeter.sh
        )}";
      };
      systemd.services.greetd.path = with pkgs; [
        socat
        jq
        coreutils
      ];
      systemd.services.trial = {
        wantedBy = [ "multi-user.target" ];
        after = [
          "multi-user.target"
          "greetd.service"
          "sshd.service"
        ];
        path = [
          "/run/wrappers"
          "/run/current-system/sw"
        ];
        serviceConfig = {
          Type = "idle";
          StandardOutput = "append:/tmp/shared/said";
          StandardError = "inherit";
        };
        script = builtins.readFile ./steps.sh;
      };
    };
}).vm
