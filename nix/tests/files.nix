# Protected files (`crates/machines/src/tests/files.rs`): the owner's keys, tokens and folders with the real kernel, sign-in, Nix, OpenSSH and
# desktop. How the kernel refuses, and what a crash of the guard does, is tried faster in `crates/protected` and `services/guard/tests/kernel.rs`,
# with `doma-small-vm files`.
{
  pkgs,
  desktop,
  vm,
  ...
}:
{
  name = "doma-files";
  test = "files";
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
      environment.systemPackages = [
        # The same names, made by somebody else.
        (pkgs.runCommand "restic-0.18" { } ''
          mkdir -p $out/bin
          cp ${pkgs.pkgsStatic.busybox}/bin/busybox $out/bin/restic
        '')
        pkgs.gh
        pkgs.libsecret
        pkgs.openssh
        pkgs.strace
        pkgs.util-linux
      ];
    };
}
