{
  description = "Doma OS: a whole computer, described by one profile";

  # Exact versions are in flake.lock. A profile without a lock file of its own uses these.
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

    # Compiles the Rust programs, and their dependencies only once.
    crane.url = "github:ipetkov/crane";

    # System state on a clean root.
    impermanence = {
      url = "github:nix-community/impermanence";
      # Only its tests use these.
      inputs.nixpkgs.follows = "";
      inputs.home-manager.follows = "";
    };

    # Disk layouts.
    disko = {
      url = "github:nix-community/disko";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # Passwords for services.
    agenix = {
      url = "github:ryantm/agenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };

    # Settings inside the home folder.
    home-manager = {
      url = "github:nix-community/home-manager/release-26.11";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs: import ./nix { inherit inputs; };
}
