# Sound and the microphone for apps in a room, see services/room/src/sound.rs.
{ pkgs, ... }:
{
  # PipeWire shows such an app nothing until its room says what.
  services.pipewire.wireplumber.configPackages = [
    (pkgs.writeTextDir "share/wireplumber/wireplumber.conf.d/60-doma-rooms.conf" (
      builtins.readFile ../../services/room/data/wireplumber.conf
    ))
  ];
  # Leads apps that only know ALSA to PulseAudio, which is all that there is in a room.
  doma.recorded.room-alsa = pkgs.alsa-plugins;
}
