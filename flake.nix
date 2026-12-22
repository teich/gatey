{
  description = "Gatey — single-binary Rust + SQLite residential gate controller for UniFi Access";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
  };

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "aarch64-darwin" "x86_64-darwin" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      packages = forAllSystems (pkgs:
        let
          lib = pkgs.lib;

          gatey-web = pkgs.buildNpmPackage {
            pname = "gatey-web";
            version = "2.0.0";
            src = lib.fileset.toSource {
              root = ./web;
              fileset = lib.fileset.difference ./web (lib.fileset.unions [
                (lib.fileset.maybeMissing ./web/node_modules)
                (lib.fileset.maybeMissing ./web/dist)
              ]);
            };
            npmDepsHash = "sha256-WfNo7bkh32VMgCBFGfXoY/uDz2aGs21yRb5/YxyrFoU=";
            installPhase = ''
              runHook preInstall
              cp -r dist "$out"
              runHook postInstall
            '';
          };

          gatey = pkgs.rustPlatform.buildRustPackage {
            pname = "gatey";
            version = "2.0.0";
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./server
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = [ pkgs.sqlite ];

            # Embed the pure-Nix-built Vite SPA into the Rust binary via rust-embed.
            preBuild = ''
              mkdir -p web
              cp -r ${gatey-web} web/dist
            '';

            # Allow ts-rs binding export tests to write into the sandbox build tree.
            preCheck = ''
              mkdir -p web/src/api/generated
            '';

            meta = {
              description = "Self-hosted single-binary residential gate controller for UniFi Access";
              mainProgram = "gatey";
            };
          };
        in
        {
          default = gatey;
          inherit gatey gatey-web;
        }
      );

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            cargo
            rustc
            clippy
            rustfmt
            nodejs_22
            ffmpeg
            sqlite
            prefetch-npm-deps
          ];
        };
      });

      nixosModules.default = { config, lib, pkgs, ... }:
        let
          cfg = config.services.gatey;
        in
        {
          options.services.gatey = {
            enable = lib.mkEnableOption "Gatey residential gate controller";

            package = lib.mkOption {
              type = lib.types.package;
              default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
              description = "The Gatey single-binary package.";
            };

            bindAddress = lib.mkOption {
              type = lib.types.str;
              default = "127.0.0.1";
              description = "Address Gatey listens on.";
            };

            port = lib.mkOption {
              type = lib.types.port;
              default = 3002;
              description = "Port Gatey listens on.";
            };

            siteName = lib.mkOption {
              type = lib.types.str;
              default = "Gatey";
              description = "Display name shown in page titles, manifest, and share messages.";
            };

            timeZone = lib.mkOption {
              type = lib.types.str;
              default = "America/Los_Angeles";
              description = "IANA time zone for gate code schedules and party mode.";
            };

            databasePath = lib.mkOption {
              type = lib.types.str;
              default = "/var/lib/gatey/gatey.sqlite";
              description = "Path to Gatey's SQLite database.";
            };

            environmentFile = lib.mkOption {
              type = lib.types.path;
              description = "systemd EnvironmentFile containing UniFi/Twilio/camera secrets.";
            };
          };

          config = lib.mkIf cfg.enable {
            users.users.gatey = {
              isSystemUser = true;
              group = "gatey";
            };
            users.groups.gatey = { };

            systemd.services.gatey = {
              description = "Gatey gate-access server (single-binary Rust)";
              after = [ "network-online.target" ];
              wants = [ "network-online.target" ];
              wantedBy = [ "multi-user.target" ];
              path = [ pkgs.ffmpeg ];
              serviceConfig = {
                User = "gatey";
                Group = "gatey";
                WorkingDirectory = "/var/lib/gatey";
                EnvironmentFile = cfg.environmentFile;
                Environment = [
                  "GATEY_BIND_ADDR=${cfg.bindAddress}"
                  "GATEY_PORT=${toString cfg.port}"
                  "GATEY_DB_PATH=${cfg.databasePath}"
                  "GATEY_SITE_NAME=${cfg.siteName}"
                  "GATEY_TIME_ZONE=${cfg.timeZone}"
                  "RUST_LOG=info"
                ];
                ExecStart = "${lib.getExe cfg.package} serve";
                StateDirectory = "gatey";
                StateDirectoryMode = "0700";
                Restart = "on-failure";
                RestartSec = "5s";
                NoNewPrivileges = true;
                ProtectSystem = "strict";
                ProtectHome = true;
                PrivateTmp = true;
                PrivateDevices = true;
                RestrictSUIDSGID = true;
                CapabilityBoundingSet = "";
                ReadWritePaths = [ "/var/lib/gatey" ];
              };
            };
          };
        };
    };
}
