# Another desktop, next to your own (docs/ARCHITECTURE.md, "Trying another desktop"). `crates/preview` starts the machine
# and says at the top of `lib.rs` what it expects from the system inside.
{
  config,
  lib,
  modulesPath,
  ...
}:
let
  inherit (config.doma) owner setup;
in
{
  imports = [ (modulesPath + "/profiles/qemu-guest.nix") ];

  # A shared desktop doesn't say whose it is.
  doma.owner = lib.mkIf (!setup ? account) "visitor";
  doma.computer = "preview";
  # A preview in a preview would have half the memory of half the memory.
  doma.previews = false;

  # The kernel is started directly. All that lasts is the home folder, and only until the owner has seen what is new in it.
  boot.loader.systemd-boot.enable = false;
  boot.loader.grub.enable = false;
  boot.initrd.availableKernelModules = [ "virtiofs" ];
  fileSystems = {
    "/" = {
      fsType = "tmpfs";
      options = [ "mode=755" ];
    };
    "/nix/store" = {
      device = "doma-store";
      fsType = "virtiofs";
      options = [ "ro" ];
      neededForBoot = true;
    };
    "/home/${owner}" = {
      device = "doma-home";
      fsType = "virtiofs";
    };
  };
  environment.persistence."/persistent/system".enable = false;

  # Nobody has to sign in, and Return opens the lock screen.
  users.users.${owner} = {
    hashedPasswordFile = lib.mkForce null;
    hashedPassword = "";
  };
  security.pam.services.doma-lock.allowNullPassword = true;
  services.greetd.settings.initial_session = {
    user = owner;
    command = "${config.doma.package}/bin/doma-session-manager";
  };

  # The store is read-only, so nothing can be built or switched to in here.
  nix.enable = false;
  system.switch.enable = false;
  doma.sources = lib.mkForce [ ];
}
