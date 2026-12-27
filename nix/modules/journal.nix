# How much of what the system, Doma and apps write is kept, for Event Viewer. The journal is in /var/log, which is in
# persistent storage. Without these limits, it takes a tenth of the disk, up to 4 GB, and crashes as much again.
{
  services.journald.settings.Journal = {
    Storage = "persistent";
    SystemMaxUse = "1G";
    MaxRetentionSec = "3month";
  };
  # The memory of apps that have crashed. systemd deletes each one after two weeks. The lines about them stay in the journal.
  systemd.coredump.settings.Coredump.MaxUse = "1G";
}
