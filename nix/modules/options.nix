# What the other modules are told. Everything here comes from JSON that Doma has checked, and is only read, never run.
{ config, lib, ... }:
let
  inherit (lib) mkOption types;
in
{
  options.doma = {
    package = mkOption {
      type = types.package;
      description = "Doma's programs.";
    };

    heic = mkOption {
      type = types.bool;
      default = true;
      description = ''
        Whether Doma shows photos in HEIC, as phones take them. Their format has patents. Without this, the program that reads
        pictures is built on this computer, because the finished one has it.
      '';
    };

    build = mkOption {
      type = types.raw;
      description = ''
        Everything that this Doma build makes itself (`nix/package.nix`). It has its own versions of all libraries, so an
        update of the owner's packages changes nothing in here.
      '';
    };

    finished = mkOption {
      type = types.nullOr types.raw;
      description = ''
        For whoever builds this system (`services/activation-helper/src/finished.rs`): which programs of Doma it needs, and
        what the source of this Doma says about those that can be downloaded. `null` if it says nothing. The system itself
        isn't made from this.
      '';
    };

    artifacts = mkOption {
      type = types.nullOr types.raw;
      default = null;
      description = "Fixed-output program downloads for this system, or null for an earlier build.";
    };

    setup = mkOption {
      type = types.raw;
      description = ''
        The checked profile for one computer, as `crates/profile/src/model.rs` describes it. Every default is filled in
        already, so the modules have none of their own.
      '';
    };

    hardware = mkOption {
      type = types.nullOr types.raw;
      default = null;
      description = "The hardware settings of the computer. Without them, whoever builds the system says what it runs on.";
    };

    computer = mkOption {
      type = types.str;
      description = "The name of the computer, in the profile and in the network.";
    };

    files = mkOption {
      type = types.functionTo types.path;
      description = "Finds a file that the setup names, and nothing beside it.";
    };

    recorded = mkOption {
      type = types.attrsOf types.path;
      default = { };
      description = ''
        What this system is made from, by its path in `<system>/doma`. A session starts with it when it can't read the
        profile, and Doma can always say what is running.
      '';
    };

    passwords = mkOption {
      type = types.nullOr types.raw;
      default = null;
      description = "`secrets.json`, the list of encrypted passwords for services, and the folder it is in.";
    };

    sources = mkOption {
      type = types.listOf types.path;
      default = [ ];
      description = "Sources of this Doma build and of everything it is made with.";
    };

    owner = mkOption {
      type = types.str;
      default =
        (config.doma.setup.account or (throw ''
          account: this profile names nobody, so there would be no way to sign in. Add an account to it:
          [account]
          name = "amber"'')
        ).name;
      defaultText = "the account in the profile";
      description = "The login name of the person whose computer this is.";
    };
  };
}
