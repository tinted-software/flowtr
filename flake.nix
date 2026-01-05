{
  inputs = {
    nixpkgs.url = "github:nixos/nixpkgs";
  };

  outputs =
    { self, nixpkgs, ... }:
    let
      eachSystem = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
        "riscv64-linux"
      ];
    in
    {
      devShells = eachSystem (
        system: with nixpkgs.legacyPackages.${system}; {
          default = mkShell rec {
            nativeBuildInputs = [
              # TODO: rustup is required because wasm32 rustc requires compiler-rt which doesn't support wasm32 atm.
              #pkgsCross.wasm32-unknown-none.buildPackages.rustc
              #rustc
              #cargo
              #rust-analyzer
              #rustfmt
              #clippy
              rustup
              nixfmt-rfc-style
              nixd
              pkg-config
            ];
            buildInputs = [
              fontconfig
              wayland
              libxkbcommon
              vulkan-loader
            ];

            LD_LIBRARY_PATH = lib.makeLibraryPath buildInputs;
          };
        }
      );
    };
}
