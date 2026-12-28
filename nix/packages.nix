# Builds the app and the server from one vendored set of crates.
{
  lib,
  stdenv,
  rustPlatform,
  makeWrapper,
  pkg-config,
  fontconfig,
  mpv,
  yt-dlp,
  pkgs,
}:

let
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.toml
      ../Cargo.lock
      ../crates
    ];
  };

  common = {
    inherit version src;
    cargoLock.lockFile = ../Cargo.lock;
    # The tests that need mpv are ignored by default. The rest run in the build.
    doCheck = true;
  };
in
{
  sync-mpv-server = rustPlatform.buildRustPackage (
    common
    // {
      pname = "sync-mpv-server";
      cargoBuildFlags = [ "--package=sync-mpv-server" ];
      cargoTestFlags = [ "--package=sync-mpv-server" ];

      meta = {
        description = "The server that keeps the rooms of sync-mpv";
        license = lib.licenses.mit;
        mainProgram = "sync-mpv-server";
        platforms = lib.platforms.unix;
      };
    }
  );

  sync-mpv = rustPlatform.buildRustPackage (
    common
    // {
      pname = "sync-mpv";
      cargoBuildFlags = [ "--package=sync-mpv" ];
      cargoTestFlags = [
        "--package=sync-mpv"
        "--package=sync-mpv-core"
        "--package=sync-mpv-player"
      ];

      nativeBuildInputs = [ makeWrapper ] ++ lib.optionals stdenv.hostPlatform.isLinux [ pkg-config ];
      buildInputs = lib.optionals stdenv.hostPlatform.isLinux [ fontconfig ];

      # mpv and yt-dlp from the system come first, so that the user's own builds
      # and settings win. The packaged ones are there if nothing else is.
      postInstall = ''
        wrapProgram $out/bin/sync-mpv \
          --suffix PATH : ${
            lib.makeBinPath [
              mpv
              yt-dlp
            ]
          } \
          ${lib.optionalString stdenv.hostPlatform.isLinux ''
            --prefix LD_LIBRARY_PATH : ${lib.makeLibraryPath (import ./runtime-libraries.nix pkgs)}
          ''}
      ''
      + lib.optionalString stdenv.hostPlatform.isLinux ''
        install -Dm644 crates/sync-mpv/assets/sync-mpv.desktop $out/share/applications/sync-mpv.desktop
        install -Dm644 crates/sync-mpv/assets/icon.svg $out/share/icons/hicolor/scalable/apps/sync-mpv.svg
      '';

      meta = {
        description = "Watch videos together, each in your own mpv";
        license = lib.licenses.mit;
        mainProgram = "sync-mpv";
        platforms = lib.platforms.linux ++ lib.platforms.darwin;
      };
    }
  );
}
