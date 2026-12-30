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
  # The worker binds only our installed nix/ at this location. The other
  # directories there are data from the frozen workspace. No incoming flake,
  # expression, package list or choice of compiler is evaluated.
  recipe = builtins.toFile "doma-folder.nix" ''
    { heic }:
    let
      pkgs = import ${own.nixpkgs} {
        system = "${pkgs.stdenv.hostPlatform.system}";
        config = {};
        overlays = [];
      };
      build = import /project/nix/package.nix {
        inherit pkgs;
        crane = ${own.crane};
      };
    in map (drv: {
      path = drv.outPath;
      plan = drv.drvPath;
    }) (build.forServer heic).serverPrograms
  '';
  state = "%S/doma/builds";
in
{
  # Before both the user's rustup proxy and the system Cargo. Keep them in
  # place so the launcher can pass through local commands under their own name.
  doma.recorded."cargo/bin/cargo" = "${package}/bin/doma-cargo";
  environment.sessionVariables.PATH = lib.mkBefore [ "/run/current-system/doma/cargo/bin" ];

  systemd.user.services.doma-build-server = {
    description = "Builds Rust projects on this computer";
    wantedBy = [ "doma-session.target" ];
    partOf = [ "doma-session.target" ];
    after = [ "doma-session.target" ];
    unitConfig = {
      ConditionUser = owner;
      ConditionPathExists = "${state}/serving";
    };
    environment = {
      DOMA_BUILD_WORKER = "${package}/bin/doma-build-worker";
      DOMA_BUILD_SYSTEMCTL = "${pkgs.systemd}/bin/systemctl";
      DOMA_FOLDER_SOURCE = source;
      DOMA_FOLDER_RECIPE = recipe;
      DOMA_FOLDER_NIX = "${config.nix.package}/bin";
      DOMA_FOLDER_BWRAP = "${pkgs.bubblewrap}/bin/bwrap";
      # Doma always keeps its own state. The ordinary cache is temporary.
      DOMA_BUILD_CACHE = "${state}/cache";
    };
    serviceConfig = {
      # Control Panel waits for the private socket and any requested TCP port.
      Type = "notify";
      NotifyAccess = "main";
      # Keep the tools through restarts and garbage collection. A change to
      # the toolchain replaces this one link when the service starts again.
      ExecStartPre = "${config.nix.package}/bin/nix build --file ${tools} --out-link ${state}/tools";
      ExecStart = "${state}/tools/bin/doma-build-env ${package}/bin/doma-build-server serve";
      TimeoutStartSec = "30min";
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
