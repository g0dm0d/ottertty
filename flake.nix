{
  description = "Terminal multiplexer whose programs outlive the window";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = {
    self,
    nixpkgs,
    rust-overlay,
  }: let
    systems = ["x86_64-linux" "aarch64-linux"];
    each = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    toolchain = pkgs:
      ((rust-overlay.lib.mkRustBin {} pkgs).fromRustupToolchainFile ./rust-toolchain.toml).override {
        targets = [
          pkgs.stdenv.hostPlatform.rust.rustcTarget
          "x86_64-unknown-linux-musl"
          "aarch64-unknown-linux-musl"
        ];
      };
  in {
    packages = each (pkgs: rec {
      ottertty = pkgs.callPackage ./nix/package.nix {rustToolchain = toolchain pkgs;};
      default = ottertty;
    });

    # Built with this flake's nixpkgs, since older ones have no Zig 0.17.
    overlays.default = final: _: {
      inherit (self.packages.${final.stdenv.hostPlatform.system}) ottertty;
    };

    nixosModules.default = {
      config,
      lib,
      pkgs,
      ...
    }: {
      options.programs.ottertty.enable = lib.mkEnableOption "ottertty, a terminal multiplexer";
      config = lib.mkIf config.programs.ottertty.enable {
        environment.systemPackages = [self.packages.${pkgs.stdenv.hostPlatform.system}.default];
      };
    };

    checks = each (pkgs: {inherit (self.packages.${pkgs.stdenv.hostPlatform.system}) ottertty;});

    devShells = each (pkgs: {
      default = pkgs.mkShell {
        nativeBuildInputs = [(toolchain pkgs) pkgs.pkg-config pkgs.zig_0_17];
        buildInputs = [pkgs.fontconfig pkgs.libx11 pkgs.libxcb pkgs.libxkbcommon pkgs.wayland];
        LD_LIBRARY_PATH = nixpkgs.lib.makeLibraryPath [pkgs.libGL pkgs.vulkan-loader pkgs.wayland];
      };
    });

    formatter = each (pkgs: pkgs.alejandra);
  };
}
