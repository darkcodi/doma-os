# Protected files (`crates/machines/src/tests/protected.rs`): the owner's keys, tokens and folders with the real kernel, sign-in, Nix,
# OpenSSH, Cargo and desktop. How the kernel refuses, and what a crash of the guard does, is tried faster in `crates/protected` and
# `services/guard/tests/kernel.rs`, with `doma-small-vm files`. The windows with the real guard and a made-up kernel are in
# `tests/cases/protected-files`.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-protected";
  test = "protected";
  nodes.machine = {
    imports = [
      vm
      (import ./lib/real-desktop.nix { inherit desktop; })
      ./lib/agent.nix
      ./lib/git-host.nix
    ];
    # Cargo and the linker beside the desktop.
    virtualisation.memorySize = 3072;
    environment.systemPackages = [
      pkgs.cargo
      pkgs.gcc
      pkgs.gh
      pkgs.openssh
      pkgs.rustc
      pkgs.util-linux
    ];
  };
}
