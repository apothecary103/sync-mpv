{
  description = "Watch videos together, each in your own mpv";

  inputs = {
    nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";

    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      fenix,
    }:
    let
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs [
          "aarch64-darwin"
          "aarch64-linux"
          "x86_64-linux"
        ] (system: f nixpkgs.legacyPackages.${system} fenix.packages.${system});

      toolchain =
        fenix:
        # All components come from the same stable release,
        # so rust-analyzer's proc-macro server matches rustc.
        fenix.stable.withComponents [
          "cargo"
          "clippy"
          "rust-analyzer"
          "rust-src"
          "rustc"
          "rustfmt"
        ];
    in
    {
      packages = forAllSystems (
        pkgs: fenix:
        let
          rustPlatform = pkgs.makeRustPlatform {
            cargo = fenix.stable.toolchain;
            rustc = fenix.stable.toolchain;
          };
          packages = pkgs.callPackage ./nix/packages.nix { inherit rustPlatform; };
        in
        {
          inherit (packages) sync-mpv sync-mpv-server;
          default = packages.sync-mpv;
        }
        // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          # The server as an OCI image: `docker load < result`.
          sync-mpv-server-image = pkgs.dockerTools.buildLayeredImage {
            name = "sync-mpv-server";
            tag = "latest";
            contents = [ pkgs.cacert ];
            config = {
              Entrypoint = [ "${packages.sync-mpv-server}/bin/sync-mpv-server" ];
              ExposedPorts."8999/tcp" = { };
              User = "65534:65534";
            };
          };
        }
      );

      devShells = forAllSystems (
        pkgs: fenix: {
          default = pkgs.mkShell {
            packages = [
              (toolchain fenix)
              pkgs.mpv
              pkgs.yt-dlp
            ]
            # What Slint needs to build on Linux.
            ++ pkgs.lib.optionals pkgs.stdenv.hostPlatform.isLinux [
              pkgs.fontconfig
              pkgs.pkg-config
            ];

            # Slint opens these at run time on Linux.
            LD_LIBRARY_PATH = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux (
              pkgs.lib.makeLibraryPath (import ./nix/runtime-libraries.nix pkgs)
            );
          };
        }
      );

      nixosModules.default = import ./nix/module.nix self;

      formatter = forAllSystems (pkgs: _: pkgs.nixfmt);
    };
}
