# Try Doma for other Linux systems (apps/try): a package for Debian, Ubuntu and their relatives, and one file for all others.
#
#   try-doma_0.2.3_amd64.deb
#   Try-Doma-0.2.3-x86_64.AppImage
#
# Both have the same folder in them: the program, the few libraries that it was linked with, and `image.toml`, which names the
# one image that it starts. So each release has an app of its own, and it is made after its image.
{
  pkgs,
  lib ? pkgs.lib,
  # Doma's program, as it is made for NixOS.
  program,
  version,
  # A folder with `doma.iso`.
  image,
}:
let
  repository = "https://github.com/${import ../repository.nix}";
  description = "Starts Doma on this computer, without a USB drive";
  icon = ../../crates/look/assets/icons/64/doma.svg;

  # Starts what is in an AppImage. It mounts the file as a folder, and needs nothing but the kernel and fusermount. A finished
  # program of the AppImage project, because it has to run on every system, and nixpkgs has none that does.
  runtime = pkgs.fetchurl {
    url = "https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64";
    hash = "sha256-L8qLRDySUQ8Ug6iD9gBhrQm0a5eLJjHIB82HOkfsJg0=";
  };

  entry = pkgs.writeText "doma-try.desktop" ''
    [Desktop Entry]
    Type=Application
    Name=Try Doma
    Comment=${description}
    Exec=/usr/lib/doma-try/doma-try
    Icon=doma-try
    Categories=System;
    StartupWMClass=doma-try
    Terminal=false
  '';

  # What the window for the password says. Without it, pkexec shows only the name of a file.
  policy = pkgs.writeText "os.doma.try.policy" ''
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE policyconfig PUBLIC "-//freedesktop//DTD PolicyKit Policy Configuration 1.0//EN"
     "http://www.freedesktop.org/standards/PolicyKit/1/policyconfig.dtd">
    <policyconfig>
      <vendor>Doma OS</vendor>
      <vendor_url>${repository}</vendor_url>
      <action id="os.doma.try.start">
        <description>Start Doma</description>
        <message>Try Doma needs your password to close all programs and start Doma</message>
        <icon_name>doma-try</icon_name>
        <defaults>
          <allow_any>no</allow_any>
          <allow_inactive>no</allow_inactive>
          <allow_active>auth_admin</allow_active>
        </defaults>
        <annotate key="org.freedesktop.policykit.exec.path">/usr/lib/doma-try/doma-try</annotate>
        <annotate key="org.freedesktop.policykit.exec.argv1">--start</annotate>
      </action>
    </policyconfig>
  '';

  control = pkgs.writeText "control" ''
    Package: try-doma
    Version: ${version}
    Architecture: amd64
    Maintainer: Doma OS <${repository}/issues>
    Installed-Size: @SIZE@
    Depends: kexec-tools, pkexec | policykit-1, systemd
    Section: admin
    Priority: optional
    Homepage: ${repository}
    Description: ${description}
     It downloads Doma, checks it, and starts it from memory. This Linux and
     its files stay as they are, and are back after a restart.
  '';

  # Finds the libraries beside it, wherever this folder is. The program says that it isn't on Doma's own desktop.
  launcher = pkgs.writeText "doma-try" ''
    #!/bin/sh
    DOMA_TRY=$(dirname "$(readlink -f "$0")")
    DOMA_FOREIGN=1
    export DOMA_TRY DOMA_FOREIGN
    exec "$DOMA_TRY/lib/ld-linux-x86-64.so.2" --library-path "$DOMA_TRY/lib" "$DOMA_TRY/bin/doma-try" "$@"
  '';

  # The folder that is in both.
  tree =
    pkgs.runCommand "doma-try-${version}"
      {
        nativeBuildInputs = [ pkgs.patchelf ];
        # Nothing in here is for a system with Nix.
        dontFixup = true;
      }
      ''
        mkdir -p $out/bin $out/lib
        cp --no-preserve=mode ${program}/bin/doma-try $out/bin/
        interpreter=$(patchelf --print-interpreter $out/bin/doma-try)
        ${lib.getExe' pkgs.glibc.bin "ldd"} ${program}/bin/doma-try | sed -n 's/.*=> \(\/nix[^ ]*\) .*/\1/p' |
          while read -r library; do cp --no-preserve=mode "$library" $out/lib/; done
        cp --no-preserve=mode "$interpreter" $out/lib/ld-linux-x86-64.so.2
        patchelf --remove-rpath $out/bin/doma-try
        cp ${launcher} $out/doma-try
        chmod 755 $out/doma-try $out/bin/doma-try $out/lib/ld-linux-x86-64.so.2
        size=$(stat --dereference --format %s ${image}/doma.iso)
        if ((size >= 2 * 1024 * 1024 * 1024)); then
          echo "doma.iso is $size bytes. A GitHub release file must be smaller than 2 GiB." >&2
          exit 1
        fi
        cat > $out/image.toml <<END
        version = "${version}"
        address = "${repository}/releases/download/v${version}/doma.iso"
        size = $size
        sha256 = "$(sha256sum < ${image}/doma.iso | cut -c 1-64)"
        END
      '';
in
pkgs.runCommand "try-doma-${version}"
  {
    nativeBuildInputs = [
      pkgs.bubblewrap
      pkgs.desktop-file-utils
      pkgs.dpkg
      pkgs.squashfsTools
    ];
    passthru = { inherit tree; };
    meta = {
      inherit description;
      homepage = repository;
      license = lib.licenses.mit;
      platforms = [ "x86_64-linux" ];
    };
  }
  ''
    mkdir $out
    desktop-file-validate ${entry}

    deb=$PWD/deb
    mkdir -p $deb/DEBIAN $deb/usr/{bin,lib}
    cp -r ${tree} $deb/usr/lib/doma-try
    ln -s ../lib/doma-try/doma-try $deb/usr/bin/doma-try
    install -Dm644 ${entry} $deb/usr/share/applications/doma-try.desktop
    install -Dm644 ${icon} $deb/usr/share/icons/hicolor/scalable/apps/doma-try.svg
    install -Dm644 ${policy} $deb/usr/share/polkit-1/actions/os.doma.try.policy
    install -Dm644 ${../../LICENSE} $deb/usr/share/doc/try-doma/copyright
    chmod -R u+w $deb
    substitute ${control} $deb/DEBIAN/control --replace-fail @SIZE@ "$(du -sk $deb/usr | cut -f 1)"
    dpkg-deb --root-owner-group -Zxz --build $deb $out/try-doma_${version}_amd64.deb

    app=$PWD/app
    cp -r ${tree} $app
    chmod -R u+w $app
    ln -s doma-try $app/AppRun
    sed 's,^Exec=.*,Exec=doma-try,' ${entry} > $app/doma-try.desktop
    cp ${icon} $app/doma-try.svg
    ln -s doma-try.svg $app/.DirIcon
    mksquashfs $app files -root-owned -noappend -no-xattrs -comp zstd -quiet
    one=$out/Try-Doma-${version}-x86_64.AppImage
    cat ${runtime} files > $one
    chmod 755 $one

    # Without a Nix store and without any library of a system, it still starts. It only gets as far as saying that there is no
    # desktop here.
    said=$(bwrap --ro-bind ${tree} /app --proc /proc --dev /dev --clearenv -- \
      /app/lib/ld-linux-x86-64.so.2 --library-path /app/lib /app/bin/doma-try 2>&1) || true
    [[ $said = *"needs Wayland"* ]] || { echo "It doesn't start elsewhere: $said" >&2; exit 1; }
  ''
