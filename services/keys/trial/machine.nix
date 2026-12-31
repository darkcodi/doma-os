# A small NixOS with the real greetd, PAM, `passwd`, logind and dbus-broker, Doma's own modules for the guard and for Doma Keys, and none of the
# rest. It is built in seconds, because Cargo compiles the few programs. `try.sh` builds and starts it, and `steps.sh` is what happens in there.
{
  programs,
  nixpkgs ? (builtins.getFlake (toString ../../..)).inputs.nixpkgs.outPath,
  # What happens in there, and more modules for that.
  steps ? ./steps.sh,
  more ? [ ],
}:
let
  put = builtins.path {
    path = programs;
    name = "doma-programs";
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
        ../../../nix/modules/options.nix
        ../../../nix/modules/guard.nix
        ../../../nix/modules/doma-keys.nix
      ]
      ++ more;
      doma = {
        package = put;
        owner = "amber";
        setup = { };
        guard.asksForRoot = false;
      };
      environment.etc."doma/system.json".text = builtins.toJSON {
        version = 1;
        owner = "amber";
        uid = 1000;
      };
      # `nix/modules/starts.nix` says in there what the system starts, and the guard begins anew when that changes.
      environment.etc."doma/starts.json".text = builtins.toJSON { };
      # A switch in the middle of a session, to a system whose service and guard are other ones.
      specialisation.newer.configuration.systemd.services = {
        doma-keys.environment.DOMA_NEWER = "1";
        doma-guard-service.environment.DOMA_NEWER = "1";
      };
      # `security.doma-keys = false`
      specialisation.off.configuration.doma.keys.enable = lib.mkForce false;
      # Another way to sign in, whose rules stand between the password and `deny`. Nobody answers there.
      specialisation.kerberos.configuration.security.krb5.enable = true;
      networking.hostName = "trial";
      system.stateVersion = "26.11";
      virtualisation = {
        graphics = false;
        memorySize = 1536;
        cores = 2;
        diskSize = 1024;
        # A disk of its own for the service, which gets full without the rest.
        emptyDiskImages = [ 64 ];
      };
      boot.kernelParams = [ "quiet" ];
      documentation.enable = false;
      services.dbus.implementation = "broker";
      # `nix/package.nix` has these in the package. Whoever asks for the guard starts it, too.
      services.dbus.packages = [
        (pkgs.writeTextDir "share/dbus-1/system.d/os.doma.conf" ''
          <!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
           "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
          <busconfig>
            <policy user="root"><allow own="os.doma.Guard"/></policy>
            <policy context="default"><allow send_destination="os.doma.Guard"/></policy>
          </busconfig>
        '')
        (pkgs.writeTextDir "share/dbus-1/system-services/os.doma.Guard.service" ''
          [D-BUS Service]
          Name=os.doma.Guard
          Exec=/run/current-system/sw/bin/false
          User=root
          SystemdService=doma-guard-service.service
        '')
      ];
      users.users.root.password = "root";
      users.users.amber = {
        isNormalUser = true;
        uid = 1000;
        extraGroups = [ "wheel" ];
        initialPassword = "amber";
      };
      security.sudo.wheelNeedsPassword = false;
      security.pam.services.passwd.rules.password.unix = {
        control = lib.mkForce "requisite";
        settings.minlen = 1;
      };
      environment.systemPackages = [
        put
        pkgs.socat
        pkgs.gawk
      ];
      environment.etc."trial/session".source = lib.mkDefault (
        pkgs.writeShellScript "session" ''
          PATH=/run/current-system/sw/bin; date +%s.%N > /tmp/session.new; mv /tmp/session.new /tmp/session; exec sleep infinity
        ''
      );
      # Types what the trial has written down, as Doma's greeter does it.
      services.greetd = {
        enable = true;
        restart = false;
        settings.default_session.command = "${pkgs.writeShellScript "greeter" (
          builtins.readFile ./greeter.sh
        )}";
      };
      systemd.services.greetd.path = [
        pkgs.socat
        pkgs.coreutils
      ];
      systemd.services.trial = {
        wantedBy = [ "multi-user.target" ];
        after = [
          "multi-user.target"
          "greetd.service"
          "doma-guard-service.service"
        ];
        path = [
          "/run/wrappers"
          "/run/current-system/sw"
          pkgs.e2fsprogs
        ];
        serviceConfig = {
          Type = "idle";
          StandardOutput = "append:/tmp/shared/said";
          StandardError = "inherit";
        };
        # Another `steps` in out takes its place, so nothing has to be built again to try something else.
        script = ''
          if [ -e /tmp/shared/steps ]; then . /tmp/shared/steps; exit; fi
          ${builtins.readFile steps}
        '';
      };
    };
}).vm
