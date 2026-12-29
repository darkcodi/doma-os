# What the small machine of **Open in VM** is made of: its kernel, the program that runs it, the one that shows its windows, and the
# libraries that every app in it may use. `crates/vm` reads `guest.json`. Nothing of Doma's own is in here, so nearly all of it comes
# finished from the cache of nixpkgs. The first program in the machine is `doma-vm-init`, which `doma-vm` brings along itself, and the
# usual Linux around apps from elsewhere is in `nix/rooms/fhs.nix`.
{
  pkgs,
  lib ? pkgs.lib,
  fonts ? [
    pkgs.dejavu_fonts
    pkgs.noto-fonts
  ],
  # With a theme for the pointer, for apps that draw it themselves.
  pointers ? pkgs.adwaita-icon-theme,
}:
let
  inherit (pkgs.stdenv) hostPlatform;
  inherit (pkgs.linuxPackages) kernel;

  # In the order to load them, what needs another one after it.
  modulesFor =
    names:
    pkgs.runCommand "vm-modules" { nativeBuildInputs = [ pkgs.kmod ]; } ''
      mkdir $out
      for name in ${lib.escapeShellArgs names}; do
        modprobe --dirname ${kernel.modules} --set-version ${kernel.modDirVersion} --show-depends "$name" |
          while read -r insmod file rest; do
            [ "$insmod" = insmod ] || continue
            name=$(basename "$file")
            [ -z "$(find $out -name "*-$name")" ] || continue
            cp "$file" "$out/$(find $out -type f | wc -l | xargs printf %03d)-$name"
          done
      done
    '';
  modules = modulesFor [
    "virtio_pci"
    "virtiofs"
    "virtio_gpu"
    "virtio_console"
  ];
  networkModules = modulesFor [
    "virtio_pci"
    "virtio_net"
  ];
  # Unpacked, it starts a tenth of a second earlier than when it unpacks itself.
  unpacked = pkgs.runCommand "vm-kernel" { nativeBuildInputs = [ pkgs.zstd ]; } ''
    mkdir $out
    from=${kernel}/${kernel.target}
    # It is somewhere in the file, behind the part that unpacks it, and begins with the mark of zstd.
    for start in $(LC_ALL=C grep -obUaP "\x28\xb5\x2f\xfd" "$from" | cut -d: -f1); do
      tail -c +$((start + 1)) "$from" | zstd -dc > $out/vmlinux 2>/dev/null || true
      [ "$(head -c 4 $out/vmlinux | tail -c 3)" = ELF ] && exit 0
    done
    echo "The kernel isn't where it was expected." >&2
    exit 1
  '';

  env = {
    PATH = "/usr/bin";
    # The graphics card stays outside of the machine, so the processor draws.
    LIBGL_ALWAYS_SOFTWARE = "1";
    VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.${hostPlatform.parsed.cpu.name}.json";
    XKB_CONFIG_ROOT = "${pkgs.xkeyboard_config}/share/X11/xkb";
    XCURSOR_PATH = "${pointers}/share/icons";
    FONTCONFIG_FILE = pkgs.writeText "vm-fonts.conf" fontsConf;
    LANG = "C.UTF-8";
  };
  # With a list of all letters in them, which each app would make for itself otherwise, at every start. NixOS has the same one.
  fontsConf = ''
    <?xml version="1.0"?>
    <!DOCTYPE fontconfig SYSTEM "urn:fontconfig:fonts.dtd">
    <fontconfig>
      <cachedir>${pkgs.makeFontsCache { fontDirectories = fonts; }}</cachedir>
      <include>${pkgs.makeFontsConf { fontDirectories = fonts; }}</include>
    </fontconfig>
  '';
  certificates = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
  # Where the libraries of nixpkgs look for what draws, and everybody for the certificates of websites.
  links = {
    "/run/opengl-driver" = "${pkgs.mesa}";
    "/etc/ssl/certs/ca-certificates.crt" = certificates;
    "/etc/ssl/certs/ca-bundle.crt" = certificates;
    "/etc/pki/tls/certs/ca-bundle.crt" = certificates;
  };

  # Everything that the machine reads. What runs outside of it (crosvm, bubblewrap) isn't in there.
  inside = pkgs.writeText "vm-inside" (
    builtins.toJSON {
      inherit env links;
      proxy = lib.getExe pkgs.wayland-proxy-virtwl;
      xwayland = lib.getExe pkgs.xwayland;
    }
  );
  closure = pkgs.closureInfo { rootPaths = [ inside ]; };
  outside = pkgs.closureInfo { rootPaths = [ pkgs.crosvm ]; };
in
pkgs.runCommand "doma-vm-guest" { nativeBuildInputs = [ pkgs.jq ]; } ''
  mkdir -p $out
  list() { find "$1" -type f | sort | jq -R . | jq -s .; }
  jq --argjson modules "$(list ${modules})" --argjson network "$(list ${networkModules})" '. + {
    crosvm: "${lib.getExe pkgs.crosvm}",
    bwrap: "${lib.getExe pkgs.bubblewrap}",
    kernel: "${
      if hostPlatform.isx86_64 then "${unpacked}/vmlinux" else "${kernel}/${kernel.target}"
    }",
    closure: "${closure}/store-paths",
    outside: "${outside}/store-paths",
    modules: $modules,
    network_modules: $network,
  }' ${inside} > $out/guest.json
''
