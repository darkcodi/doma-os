# The part of the internet that Doma asks for updates, on the computer itself, because a test has no network: GitHub, the
# channels of NixOS and its releases. The addresses, the certificates, Git and the archives are like the real ones, so
# everything on Doma's side is what runs on every computer.
#
# There is one version of nixpkgs after the one that this repository uses. In it, foot is newer, and the message of its commit
# says that this closes a security hole.
#
# With `doma` it is the other way round: there is a newer Doma, and nothing newer in nixpkgs.
{
  inputs,
  pkgs,
  # A release of Doma after the one that the computer has: its `version`, and `source`, a folder with all of its files.
  doma ? null,
}:
let
  inherit (inputs.nixpkgs) lib;
  list = (lib.importJSON ../../catalog/sources.json).nixpkgs.packages;
  own = (lib.importJSON ../../../flake.lock).nodes.nixpkgs.locked;

  # Commits without files. Everything in them is fixed, and so their names are, too. The first one stands for the nixpkgs of
  # this repository, because nobody can make a commit that follows a real one without having all of them.
  old = {
    revision = "4366a402a599c24097c7598be701d9242f742d47";
    time = 1797992934;
    version = "1.28.0";
  };
  new = {
    revision = "231439a847855054aa7ac41b8faca96ff1fee2bb";
    time = 1798079334;
    inherit ((import ./newer-foot.nix) { }) version;
  };
  # What the channel leads to.
  newest = if doma == null then new else old // { revision = own.rev; };
  place = version: "nixos/26.11/nixos-26.11.${lib.substring 0 12 version.revision}";

  repositories =
    pkgs.runCommand "repositories"
      {
        nativeBuildInputs = [ pkgs.gitMinimal ];
        env = {
          GIT_AUTHOR_NAME = "Nixpkgs";
          GIT_AUTHOR_EMAIL = "nixpkgs@example.org";
          GIT_COMMITTER_NAME = "Nixpkgs";
          GIT_COMMITTER_EMAIL = "nixpkgs@example.org";
        };
      }
      ''
        commit() { # time, message, more
          export GIT_AUTHOR_DATE="@$1 +0000" GIT_COMMITTER_DATE="@$1 +0000"
          git commit-tree "$(git mktree </dev/null)" -m "$2" "''${@:3}"
        }
        mkdir -p $out/NixOS $out/darkcodi
        git init --quiet --bare --template= $out/NixOS/nixpkgs
        cd $out/NixOS/nixpkgs
        old=$(commit ${toString old.time} Release)
        new=$(commit ${toString new.time} $'foot: ${old.version} -> ${new.version}\n\nFixes CVE-2026-12345.' -p $old)
        [ "$old $new" = "${old.revision} ${new.revision}" ] || { echo "the commits are $old and $new"; exit 1; }
        git update-ref refs/heads/nixos-26.11 $new
        git config uploadpack.allowFilter true

        # Doma itself.
        git init --quiet --bare --template= $out/darkcodi/doma-os
        cd $out/darkcodi/doma-os
        git update-ref refs/tags/v1.0 $(commit ${toString old.time} Doma)
        ${lib.optionalString (doma != null) ''
          export GIT_INDEX_FILE=$PWD/files
          git --work-tree=${doma.source} add --all --force
          # Nothing asks for the commits before it.
          git update-ref refs/tags/v${doma.version} $(git commit-tree $(git write-tree) -m Doma)
          rm $GIT_INDEX_FILE
        ''}
      '';

  archive = pkgs.runCommand "nixpkgs.tar.gz" { nativeBuildInputs = [ pkgs.pigz ]; } ''
    cp -r --no-preserve=ownership ${inputs.nixpkgs} nixpkgs-${new.revision}
    chmod -R u+w nixpkgs-${new.revision}
    foot=nixpkgs-${new.revision}/pkgs/by-name/fo/foot
    mv $foot/package.nix $foot/original.nix
    cp ${./newer-foot.nix} $foot/newer.nix
    echo '{ callPackage }: (callPackage ./original.nix { }).overrideAttrs (import ./newer.nix)' > $foot/package.nix
    tar --create --sort=name --mtime=@${toString new.time} --owner=0 --group=0 --numeric-owner \
      nixpkgs-${new.revision} | pigz -n -p $NIX_BUILD_CORES > $out
  '';

  # GitHub names the folder in it after the commit, and Nix leaves that name out.
  sourceOfDoma = pkgs.runCommand "doma-os.tar.gz" { } ''
    tar --create --gzip --sort=name --mtime=@${toString new.time} --owner=0 --group=0 --numeric-owner --mode=u+w \
      --transform=s,^\\.,doma-os,S --directory=${doma.source} --file=$out .
  '';

  # What NixOS publishes about its versions.
  releases = pkgs.runCommand "releases" { nativeBuildInputs = [ pkgs.brotli ]; } ''
    old=$out/${place old} new=$out/${place new}
    mkdir -p $old $new
    echo -n ${old.revision} > $old/git-revision
    echo -n ${newest.revision} > $new/git-revision
    ln -s ${pkgs.fetchurl { inherit (list) url hash; }} $old/packages.json.br
    brotli --decompress --stdout $old/packages.json.br > list
    sed --in-place --regexp-extended \
      's/("name":"foot-)${old.version}(".{0,1500}"version":")${old.version}"/\1${new.version}\2${new.version}"/' list
    grep --quiet '"name":"foot-${new.version}"' list
    brotli -q 5 --stdout list > $new/packages.json.br
    cat > $out/list.xml <<END
    <ListBucketResult><IsTruncated>false</IsTruncated>
    <Contents><Key>${place old}</Key></Contents><Contents><Key>${place new}</Key></Contents></ListBucketResult>
    END
  '';

  hosts = [
    "github.com"
    "channels.nixos.org"
    "releases.nixos.org"
    "nix-releases.s3.amazonaws.com"
  ];
  certificates = pkgs.runCommand "certificates" { nativeBuildInputs = [ pkgs.openssl ]; } ''
    mkdir $out
    cd $out
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 36500 -subj "/CN=Authority of the test" \
      -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign -keyout /dev/null -out authority.pem \
      -keyout authority.key
    openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 36500 -subj "/CN=github.com" \
      -CA authority.pem -CAkey authority.key -addext basicConstraints=critical,CA:FALSE \
      -addext extendedKeyUsage=serverAuth -addext keyUsage=critical,digitalSignature \
      -addext "subjectAltName=${lib.concatMapStringsSep "," (host: "DNS:${host}") hosts}" \
      -keyout server.key -out server.pem
    chmod a+r server.key
    rm authority.key
  '';
  secure = {
    onlySSL = true;
    sslCertificate = "${certificates}/server.pem";
    sslCertificateKey = "${certificates}/server.key";
  };
in
assert own.lastModified == old.time;
{
  inherit old new;

  module = {
    networking.hosts."127.0.0.1" = hosts;
    security.pki.certificateFiles = [ "${certificates}/authority.pem" ];
    services.fcgiwrap.instances.git = {
      process = {
        user = "nginx";
        group = "nginx";
      };
      socket = {
        user = "nginx";
        group = "nginx";
      };
    };
    services.nginx = {
      enable = true;
      virtualHosts = {
        "github.com" = secure // {
          locations = {
            "~ ^/.+/(info/refs|git-upload-pack)$".extraConfig = ''
              include ${pkgs.nginx}/conf/fastcgi_params;
              fastcgi_param SCRIPT_FILENAME ${pkgs.gitMinimal}/libexec/git-core/git-http-backend;
              fastcgi_param GIT_PROJECT_ROOT ${repositories};
              fastcgi_param GIT_HTTP_EXPORT_ALL 1;
              fastcgi_param GIT_PROTOCOL $http_git_protocol;
              fastcgi_param GIT_CONFIG_COUNT 1;
              fastcgi_param GIT_CONFIG_KEY_0 safe.directory;
              fastcgi_param GIT_CONFIG_VALUE_0 *;
              fastcgi_param PATH_INFO $uri;
              fastcgi_pass unix:/run/fcgiwrap-git.sock;
            '';
          }
          // (
            if doma == null then
              { "= /NixOS/nixpkgs/archive/${new.revision}.tar.gz".alias = archive; }
            else
              {
                "~ ^/darkcodi/doma-os/archive/[0-9a-f]+\\.tar\\.gz$".alias = sourceOfDoma;
                "~ ^/darkcodi/doma-os/raw/[0-9a-f]+/(.+)$".alias = "${doma.source}/$1";
              }
          );
        };
        "channels.nixos.org" = secure // {
          locations."/nixos-26.11/".return = "302 https://releases.nixos.org/${place new}/git-revision";
        };
        "releases.nixos.org" = secure // {
          root = releases;
        };
        "nix-releases.s3.amazonaws.com" = secure // {
          locations."/".extraConfig = ''
            root ${releases};
            try_files /list.xml =404;
          '';
        };
      };
    };
    # What the cache of NixOS would have.
    system.extraDependencies =
      lib.optionals (doma == null)
        (pkgs.foot.overrideAttrs (import ./newer-foot.nix)).all;
  };
}
