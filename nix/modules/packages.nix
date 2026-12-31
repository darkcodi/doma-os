# No package younger than a few days, for the tools that programmers get packages with (docs/SECURITY.md). Each of them has a
# setting for that. Here it goes into the file that counts last, so what somebody has in their home folder or in a project goes
# first.
#
# pnpm isn't here: it has no such file, and it would refuse projects whose lock file names a young version.
{
  config,
  lib,
  ...
}:
let
  days = config.doma.setup.packages.minimum-days or 7;
  on = days != 0;
in
{
  # Cargo has no file for a whole system, but it looks into each folder from the project up to the root. The link is always
  # there, because one from before would stay until the next restart. Cargo from 1.100 knows the setting.
  systemd.tmpfiles.settings.doma."/.cargo/config.toml"."L+".argument = toString (
    builtins.toFile "cargo-config.toml" (
      if on then
        ''
          # From Doma. ~/.cargo/config.toml goes first.
          [registry]
          global-min-publish-age = "${toString days} days"
        ''
      else
        "# Turned off in the profile: packages.minimum-days\n"
    )
  );

  environment.etc = lib.mkIf on {
    npmrc.text = lib.mkDefault "min-release-age=${toString days}\n";
    # The section for all commands, because one that doesn't know an option leaves it out.
    "pip.conf".text = lib.mkDefault ''
      [global]
      uploaded-prior-to = P${toString days}D
    '';
    # Only for `uv pip`. For all of uv, projects that have a lock file already would count as out of date.
    "uv/uv.toml".text = lib.mkDefault ''
      [pip]
      exclude-newer = "${toString days} days"
    '';
  };
  # Otherwise npm looks for it in the Nix store.
  environment.sessionVariables = lib.mkIf on {
    NPM_CONFIG_GLOBALCONFIG = lib.mkDefault "/etc/npmrc";
  };
}
