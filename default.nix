{ pkgs, ... }:
let
  inherit (pkgs) lib;
  manifest = lib.importTOML ./Cargo.toml;
in
pkgs.rustPlatform.buildRustPackage {
  pname = "gh-tui";
  inherit (manifest.package) version;
  # Only what Cargo reads: no target/, plugins or docs but the config examples and README a test loads.
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./README.md
      ./crates
      ./src
      ./tests
      ./examples
      ./docs/examples
    ];
  };
  cargoLock.lockFile = ./Cargo.lock;
  nativeBuildInputs = [ pkgs.makeWrapper ];
  # gh-tui asks gh for GitHub data and git for the origin remote. These come last on PATH,
  # so a gh or git the user already has is used first.
  postFixup = ''
    wrapProgram "$out/bin/gh-tui" --suffix PATH : "${
      lib.makeBinPath [
        pkgs.gh
        pkgs.git
      ]
    }"
  '';
  meta = {
    inherit (manifest.package) description;
    homepage = manifest.package.repository;
    license = lib.licenses.mit;
    mainProgram = "gh-tui";
    platforms = lib.platforms.linux;
  };
}
