{
  description = "Pull request review management in the terminal";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      eachSystem = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
    in
    {
      packages = eachSystem (
        system:
        let
          gh-tui = import ./default.nix { pkgs = nixpkgs.legacyPackages.${system}; };
        in
        {
          default = gh-tui;
          inherit gh-tui;
        }
      );
    };
}
