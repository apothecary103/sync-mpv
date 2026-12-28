# A NixOS service for the server.
#
#   services.sync-mpv-server = {
#     enable = true;
#     openFirewall = true;
#   };
self:
{
  config,
  lib,
  pkgs,
  ...
}:

let
  cfg = config.services.sync-mpv-server;
  inherit (lib) mkOption types;
in
{
  options.services.sync-mpv-server = {
    enable = lib.mkEnableOption "the sync-mpv server";

    package = mkOption {
      type = types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.sync-mpv-server;
      defaultText = lib.literalExpression "sync-mpv.packages.\${system}.sync-mpv-server";
      description = "The server package to run.";
    };

    address = mkOption {
      type = types.str;
      default = "0.0.0.0";
      example = "127.0.0.1";
      description = "The address to listen on. Use 127.0.0.1 behind a reverse proxy on the same machine.";
    };

    port = mkOption {
      type = types.port;
      default = 8999;
      description = "The port to listen on.";
    };

    openFirewall = mkOption {
      type = types.bool;
      default = false;
      description = "Whether to open the port in the firewall.";
    };

    passwordFile = mkOption {
      type = types.nullOr types.path;
      default = null;
      example = "/run/secrets/sync-mpv-password";
      description = ''
        A file with a password that clients must send. The file stays out of the Nix store,
        and systemd passes it to the service as a credential.
      '';
    };

    trustProxy = mkOption {
      type = types.bool;
      default = false;
      description = ''
        Whether to read client addresses and hosts from X-Forwarded-For and X-Forwarded-Host.
        Turn this on only behind a reverse proxy that sets them.
      '';
    };

    downloadUrl = mkOption {
      type = types.nullOr types.str;
      default = null;
      description = "A page to download the app from, shown on invite pages.";
    };

    maxRooms = mkOption {
      type = types.ints.positive;
      default = 1000;
      description = "The most rooms at the same time.";
    };
  };

  config = lib.mkIf cfg.enable {
    networking.firewall.allowedTCPPorts = lib.mkIf cfg.openFirewall [ cfg.port ];

    systemd.services.sync-mpv-server = {
      description = "sync-mpv server";
      wantedBy = [ "multi-user.target" ];
      after = [ "network.target" ];

      environment = {
        SYNC_MPV_LISTEN =
          if lib.hasInfix ":" cfg.address then
            "[${cfg.address}]:${toString cfg.port}"
          else
            "${cfg.address}:${toString cfg.port}";
        SYNC_MPV_MAX_ROOMS = toString cfg.maxRooms;
        SYNC_MPV_TRUST_PROXY = if cfg.trustProxy then "1" else "0";
      }
      // lib.optionalAttrs (cfg.downloadUrl != null) { SYNC_MPV_DOWNLOAD_URL = cfg.downloadUrl; }
      // lib.optionalAttrs (cfg.passwordFile != null) {
        SYNC_MPV_PASSWORD_FILE = "%d/password";
      };

      serviceConfig = {
        ExecStart = lib.getExe cfg.package;
        LoadCredential = lib.optional (cfg.passwordFile != null) "password:${cfg.passwordFile}";
        Restart = "on-failure";

        DynamicUser = true;
        CapabilityBoundingSet = "";
        LockPersonality = true;
        MemoryDenyWriteExecute = true;
        NoNewPrivileges = true;
        PrivateDevices = true;
        PrivateTmp = true;
        ProtectClock = true;
        ProtectControlGroups = true;
        ProtectHome = true;
        ProtectHostname = true;
        ProtectKernelLogs = true;
        ProtectKernelModules = true;
        ProtectKernelTunables = true;
        ProtectProc = "invisible";
        ProtectSystem = "strict";
        RestrictAddressFamilies = [
          "AF_INET"
          "AF_INET6"
        ];
        RestrictNamespaces = true;
        RestrictRealtime = true;
        SystemCallArchitectures = "native";
        SystemCallFilter = [ "@system-service" ];
      };
    };
  };
}
