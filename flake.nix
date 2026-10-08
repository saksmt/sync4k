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
          rustToolchain =
            let
              rust = prev.rust-bin;
            in
            if builtins.pathExists ./rust-toolchain.toml then
              rust.fromRustupToolchainFile ./rust-toolchain.toml
            else if builtins.pathExists ./rust-toolchain then
              rust.fromRustupToolchainFile ./rust-toolchain
            else
              rust.selectLatestNightlyWith (
                toolchain:
                toolchain.default.override {
                  extensions = [
                    "rust-src"
                    "rustfmt"
                    "clippy"
                  ];
                  targets =
                    let
                      linux-only-arch = [ ];
                      mac-only-arch = [ ];
                      arch = [
                        "x86_64"
                        "aarch64"
                      ];
                      linux = [
                        "unknown-linux-gnu"
                        "unknown-linux-musl"
                      ];
                      mac = [ "apple-darwin" ];
                      mk-triples =
                        oses: arches: builtins.concatMap (os: builtins.map (arch: "${arch}-${os}") arches) oses;
                      flatten = builtins.concatMap (it: it);
                    in
                    flatten [
                      (mk-triples linux (arch ++ linux-only-arch))
                      (mk-triples mac (arch ++ mac-only-arch))
                    ];
                }
              );
        };
        pkgs = import nixpkgs { inherit system overlays; };
        buildDeps = with pkgs; [
          rustToolchain
          rust-analyzer
          cargo-machete
          cargo-shear
          cargo-udeps
          cargo-features-manager
          cargo-edit
          mold
        ];
        runtimeDeps = [ ];

        naersk' =
          with pkgs;
          callPackage naersk {
            cargo = rustToolchain;
            rustc = rustToolchain;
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
        defaultPackage = naersk'.buildPackage {
          src = ./.;
          buildInputs = runtimeDeps;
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
    );
}
