# The clean root, with the power cut inside `doma-root-reset` in the initrd (`crates/machines/src/tests/root_reset.rs`).
{ vm, ... }:
{
  name = "doma-root-reset";
  test = "root-reset";
  nodes.machine = {
    imports = [
      vm
      ./lib
    ];
    boot.initrd.systemd.contents."/etc/cut-reset.sh".source = ./lib/cut-reset.sh;
    boot.initrd.systemd.services.doma-root-reset.environment.BASH_ENV = "/etc/cut-reset.sh";
  };
}
