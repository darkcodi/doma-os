# What a key says that means something else than the kernel believes.
{
  # F12 of a ThinkPad from 2013 to 2016, such as the T460s, has a picture of six tiles and is for all apps. The kernel calls
  # it KEY_FILE, because it opened "Computer" in Windows 7. On other keyboards that key has a folder on it. The one for all
  # apps is KEY_ALL_APPLICATIONS, or KEY_DASHBOARD with its older name. `compositor/src/seat/shortcuts.rs` has it.
  services.udev.extraHwdb = ''
    evdev:name:ThinkPad Extra Buttons:dmi:bvn*:bvr*:bd*:svnLENOVO*:pn*:*
     KEYBOARD_KEY_1f=dashboard
  '';
}
