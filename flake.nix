{
  inputs = {
    naersk.url = "github:nix-community/naersk/master";
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      self,
      nixpkgs,
      utils,
      naersk,
      rust-overlay,
    }:
    utils.lib.eachDefaultSystem (
      system:
      let
        overlays = [
          rust-overlay.overlays.default
          toolchainOverlay
        ];
        toolchainOverlay = final: prev: {
          rustToolchain = prev.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
        };
        pkgs = import nixpkgs { inherit system overlays; };
        buildDeps = with pkgs; [
          rustToolchain
          rust-analyzer
          cargo-machete
          cargo-shear
          cargo-edit
          mold
          nixfmt
          rsync
        ];
        runtimeDeps = [ ];

        naersk' =
          with pkgs;
          callPackage naersk {
            cargo = rustToolchain;
            rustc = rustToolchain;
            clippy = rustToolchain;
          };

        shellHook = ''
          mkdir -p .pkgs &>/dev/null
          # only copy rust package if flake.lock changes since last copy
          test -f .pkgs/flake.lock && cmp -s flake.lock .pkgs/flake.lock || rsync \
                  --recursive \
                  --delete \
                  --times \
                  --atimes \
                  --copy-links \
                  --perms \
                  --chmod=ugo=rwX \
                  $(rustc --print sysroot)/ \
                  .pkgs/rustc
          cp -f flake.lock .pkgs/ &>/dev/null

          rm -f .pkgs/cc &>/dev/null
          ln -s "${pkgs.stdenv.cc}" "$(readlink -f .pkgs)/cc"

          rm -f .pkgs/mold &>/dev/null
          ln -s "${pkgs.mold}" "$(readlink -f .pkgs)/mold"

          rustCoreSrcLibRs="$(find .pkgs/rustc -type f -path '*/core/src/lib.rs')"

          export RUST_SRC_ROOT_DIR="$(dirname "$(dirname "$(dirname "''${rustCoreSrcLibRs}")")")"
          export RUST_BIN_DIR=".pkgs/rustc/bin"
          export CC="gcc"

          printRustPaths() {
              local dim="$(echo -en "\033")[2m"
              local bright="$(echo -en "\033")[1m"
              local clr="$(echo -en "\033")[0m"

              local ccDir="$(readlink -f .pkgs)/cc"

              local rustSrcAbsolutePath=$(readlink -m "''${RUST_SRC_ROOT_DIR}")
              local borderPart="''${rustSrcAbsolutePath//?/'─'}"
              local border="────────────────────────────────────────────────────''${borderPart}"

              local rustBinDirSpacingDiff="''${RUST_SRC_ROOT_DIR:''${#RUST_BIN_DIR}}"
              local ccDirSpacingDiff="''${RUST_SRC_ROOT_DIR:''${#ccDir}}"
              local rustBinDirVisualSpacing="$(printf %14s)''${rustBinDirSpacingDiff//?/' '}"
              local ccDirVisualSpacing="$(printf %68s)''${ccDirSpacingDiff//?/' '}"

              echo ""
              echo "''${dim}╭''${border}╮''${clr}"
              echo "''${dim}│''${clr} rust bin directory (''${bright}\$RUST_BIN_DIR''${clr}): ''${bright}$(readlink -m "''${RUST_BIN_DIR}")''${clr} ''${rustBinDirVisualSpacing}''${dim}│''${clr}"
              echo "''${dim}│''${clr} rust sources root directory (''${bright}\$RUST_SRC_ROOT_DIR''${clr}): ''${bright}''${rustSrcAbsolutePath}''${clr} ''${dim}│''${clr}"
              echo "''${dim}│''${clr} cc directory: ''${bright}''${ccDir}''${clr} ''${ccDirVisualSpacing}''${dim}│''${clr}"
              echo "''${dim}╰''${border}╯''${clr}"
              echo ""

              echo ""
              echo "Hint on setting up your IDE:"
              echo " - set RUST_* env variables as needed"
              echo " - ''${bright}!important for avoiding rebuilds!''${clr} set CC env variable to ''${dim}gcc''${clr}"
              echo " - add cc directory's /bin to PATH"
              echo ""

              # motivation - rsync updates create times (to not do that root priveleges are required)
              # which leads to re-index in IDEA, so we try to only copy package if actuall changes happen
              echo "''${bright}!!! To force update local bin & source directories from actual nixpkgs delete .pkgs (rm -rf .pkgs) !!!''${clr}"
          }

          printRustPaths
        '';
      in
      {
        packages.default = naersk'.buildPackage {
          src = ./.;
          buildInputs = runtimeDeps;
          # naersk's default two-phase build compiles a stubbed source tree
          # (empty build.rs), which trips the workspace's
          # unused_dependencies lint on the real build-dependencies. Build the
          # real sources in a single step so the lints see actual code.
          singleStep = true;
        };
        checks = with pkgs; {
          file-sizes =
            runCommand "check-file-sizes"
              {
                nativeBuildInputs = [
                  bash
                  coreutils
                  findutils
                ];
              }
              ''
                bash ${./.}/scripts/check-file-sizes.sh ${./.}
                touch $out
              '';
          # naersk runs fmt mode as `cargo fmt -- $cargo_fmt_options`, so a
          # `--all` added to cargoFmtOptions would reach rustfmt, which
          # rejects it. From the workspace root cargo fmt already formats
          # every member (all path dependencies are members too), so the
          # check matches the gate's `cargo fmt --all -- --check`.
          fmt = naersk'.buildPackage {
            src = ./.;
            mode = "fmt";
            singleStep = true;
          };
          nixfmt =
            runCommand "check-nixfmt"
              {
                nativeBuildInputs = [ nixfmt ];
              }
              ''
                nixfmt --check ${./.}/flake.nix
                touch $out
              '';
          # singleStep: naersk's stubbed two-phase pre-build trips the
          # workspace lints before the real sources are compiled.
          clippy = naersk'.buildPackage {
            src = ./.;
            mode = "clippy";
            release = false;
            singleStep = true;
            cargoBuildOptions =
              options:
              options
              ++ [
                "--workspace"
                "--all-targets"
                "--features"
                "integration-tests"
              ];
          };
          tests = naersk'.buildPackage {
            src = ./.;
            mode = "test";
            release = false;
            singleStep = true;
            cargoTestOptions =
              options:
              options
              ++ [
                "-p"
                "apply4k"
              ];
            # The unit suite builds a kube client, and the build sandbox
            # ships no system CA store; point the TLS loader at cacert.
            SSL_CERT_FILE = "${cacert}/etc/ssl/certs/ca-bundle.crt";
            # The unit suite binds a loopback HTTP server for a mock API;
            # the Darwin sandbox blocks it without this exception.
            __darwinAllowLocalNetworking = true;
          };
        };
        devShells = {
          default =
            with pkgs;
            mkShell {
              buildInputs = buildDeps ++ runtimeDeps ++ [ valgrind ];
              inherit shellHook;
            };
          integration-tests =
            with pkgs;
            mkShell {
              buildInputs =
                buildDeps
                ++ runtimeDeps
                ++ [
                  valgrind
                  kubernetes
                  etcd
                ];
              inherit shellHook;
            };
        };
      }
    )
    // {
      overlays.default = final: prev: {
        sync4k = self.packages.${final.system}.default;
      };
    };
}
