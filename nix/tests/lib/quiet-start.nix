# For a test that looks at what a computer does before its system runs.
{ lib, pkgs, ... }:
{
  environment.systemPackages = [ pkgs.efibootmgr ];
  # The driver of the test wants to see every message of the kernel. Whoever sits here doesn't.
  boot.consoleLogLevel = lib.mkForce 3;
  # As the installer does it for a real display. Otherwise Plymouth waits eight seconds for one.
  boot.initrd.kernelModules = [ "bochs" ];
}
