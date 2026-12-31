# The client is part of Doma. Only a build server downloads a compiler.
{ own, source }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  inherit (config.doma) package owner;
  # A file of pinned inputs, as in make-apps.nix. A reference to the result
  # here would install the toolchain even on a computer that only sends builds.
  tools = builtins.toFile "build-tools.nix" ''
    import ${source}/nix/build-tools.nix {
      nixpkgs = ${own.nixpkgs};
      crane = ${own.crane};
      system = "${pkgs.stdenv.hostPlatform.system}";
    }
  '';
  state = "%S/doma/builds";
in
{
  # Before both the user's rustup proxy and the system Cargo. Keep them in
  # place so the launcher can pass through local commands under their own name.
  doma.recorded."cargo/bin/cargo" = "${package}/bin/doma-cargo";
  environment.sessionVariables.PATH = lib.mkBefore [ "/run/current-system/doma/cargo/bin" ];

  # About 1 GB, the first time. The profile service starts it when somebody chooses the local build server, and makes the change
  # once it is over (`services/build-server/src/wait.rs`). The server starts it for newer tools, and doesn't wait for them.
  systemd.user.services.doma-build-tools = {
    description = "Gets the compiler and its tools for Build server";
    partOf = [ "doma-session.target" ];
    unitConfig.ConditionUser = owner;
    # An update of Doma isn't a reason to begin again.
    restartIfChanged = false;
    serviceConfig = {
      Type = "oneshot";
      ExecStart = "${package}/bin/doma-build-server get-tools --nix ${config.nix.package}/bin/nix --from ${tools}";
      UMask = "0077";
      NoNewPrivileges = true;
      Nice = 10;
      IOSchedulingClass = "idle";
      CPUWeight = 10;
      IOWeight = 10;
      MemoryMax = "55%";
      OOMScoreAdjust = 500;
    };
  };

  systemd.user.services.doma-build-server = {
    description = "Builds Rust projects on this computer";
    wantedBy = [ "doma-session.target" ];
    partOf = [ "doma-session.target" ];
    after = [ "doma-session.target" ];
    unitConfig = {
      ConditionUser = owner;
      # Without its tools, it could only fail.
      ConditionPathExists = [
        "${state}/serving"
        "${state}/tools/bin/doma-build-env"
      ];
    };
    environment = {
      DOMA_BUILD_WORKER = "${package}/bin/doma-build-worker";
      DOMA_BUILD_SYSTEMCTL = "${pkgs.systemd}/bin/systemctl";
      DOMA_FOLDER_SOURCE = source;
      # Doma always keeps its own state. The ordinary cache is temporary.
      DOMA_BUILD_CACHE = "${state}/cache";
    };
    serviceConfig = {
      # Control Panel waits for the private socket and any requested TCP port.
      Type = "notify";
      NotifyAccess = "main";
      # Older tools work, too, so this never waits for newer ones.
      ExecStartPre = "-${package}/bin/doma-build-server renew-tools --from ${tools}";
      ExecStart = "${state}/tools/bin/doma-build-env ${package}/bin/doma-build-server serve";
      TimeoutStartSec = "2min";
      Restart = "on-abnormal";
      UMask = "0077";
      NoNewPrivileges = true;
      Nice = 10;
      IOSchedulingClass = "idle";
      CPUWeight = 10;
      IOWeight = 10;
      MemoryHigh = "45%";
      MemoryMax = "55%";
      MemorySwapMax = "5%";
      TasksMax = 6000;
      OOMScoreAdjust = 500;
    };
  };
}
