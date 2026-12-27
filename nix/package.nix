{
  lib,
  stdenv,
  makeRustPlatform,
  rustToolchain, # with the standard libraries for *-unknown-linux-musl
  fetchzip,
  autoPatchelfHook,
  pkg-config,
  zig_0_17,
  fontconfig,
  libGL,
  libx11,
  libxcb,
  libxkbcommon,
  vulkan-loader,
  wayland,
}: let
  rustPlatform = makeRustPlatform {
    cargo = rustToolchain;
    rustc = rustToolchain;
  };
  # libghostty-rs would download these. The version is GHOSTTY_VERSION in its libghostty-vt-sys/build.rs.
  ghostty = "1.1.0";
  ghosttySource = fetchzip {
    url = "https://release.files.ghostty.org/libghostty-vt/${ghostty}/libghostty-vt-${ghostty}.tar.gz";
    hash = "sha256-gPmpCn3p+TerGwXPDBaaISF7LvYbFeAAaZuIkU66eAQ=";
  };
  ghosttyDeps = fetchzip {
    url = "https://release.files.ghostty.org/libghostty-vt/${ghostty}/libghostty-vt-${ghostty}-deps.tar.gz";
    hash = "sha256-bqi6TjqxfMtLYyStfHeqZBPsapfdJHVT3ILxL7u+kEQ=";
  };
  arch = stdenv.hostPlatform.parsed.cpu.name;
  other =
    if arch == "x86_64"
    then "aarch64"
    else "x86_64";
  root = ../.;
in
  stdenv.mkDerivation {
    pname = "ottertty";
    version = (lib.importTOML ../Cargo.toml).workspace.package.version;

    src = lib.fileset.toSource {
      inherit root;
      fileset = lib.fileset.unions [
        ../.cargo
        ../Cargo.lock
        ../Cargo.toml
        ../LICENSE
        ../assets/icon.svg
        ../crates
        ../packaging/linux
        ../scripts
      ];
    };

    cargoDeps = rustPlatform.importCargoLock {
      lockFile = ../Cargo.lock;
      outputHashes."libghostty-vt-0.2.1" = "sha256-ffy31O/vKSRGKiUQDlrtdd39SxDXjs51idF+XMtG5sA=";
    };

    nativeBuildInputs = [
      autoPatchelfHook
      pkg-config
      rustPlatform.cargoSetupHook
      rustToolchain
      zig_0_17
    ];
    buildInputs = [
      fontconfig
      libx11
      libxcb
      libxkbcommon
      stdenv.cc.cc.lib
      wayland
    ];
    # The window loads these only once it runs.
    runtimeDependencies = [
      libGL
      vulkan-loader
      wayland
    ];

    # Zig is only the compiler here.
    dontUseZigConfigure = true;
    dontUseZigBuild = true;
    dontUseZigCheck = true;
    dontUseZigInstall = true;

    env.GHOSTTY_ZIG_SYSTEM_DIR = ghosttyDeps;

    # `ottertty` is static, as in the other packages: the window also puts it on hosts without Nix.
    buildPhase = ''
      runHook preBuild
      # cargoSetupHook asks for the system's AWS-LC. Only the download that Nix does itself would use it.
      unset AWS_LC_SYS_USE_SYSTEM
      export HOME=$TMPDIR ZIG_GLOBAL_CACHE_DIR=$TMPDIR/zig-cache
      cp -r ${ghosttySource} "$TMPDIR/ghostty"
      chmod -R u+w "$TMPDIR/ghostty"
      export GHOSTTY_SOURCE_DIR=$TMPDIR/ghostty
      patchShebangs scripts
      cargo build --release --frozen -p ottertty-app
      scripts/build-linux.sh ${arch}
      scripts/build-linux.sh ${other}
      runHook postBuild
    '';

    installPhase = ''
      runHook preInstall
      install -Dm755 -t "$out/bin" target/release/ottertty-app target/${arch}-unknown-linux-musl/release/ottertty
      install -Dm755 target/${other}-unknown-linux-musl/release/ottertty \
        "$out/lib/ottertty/hosts/ottertty-linux-${other}"
      scripts/linux-files.sh "$out" "$out/bin/ottertty"
      runHook postInstall
    '';

    # The one for the other kind of processor is left as it is.
    stripExclude = ["lib/ottertty/hosts/*"];

    doInstallCheck = true;
    installCheckPhase = ''
      runHook preInstallCheck
      "$out/bin/ottertty" --version
      runHook postInstallCheck
    '';

    meta = {
      description = "Terminal multiplexer whose programs outlive the window";
      homepage = "https://github.com/g0dm0d/ottertty";
      license = lib.licenses.gpl3Only;
      platforms = ["x86_64-linux" "aarch64-linux"];
      mainProgram = "ottertty";
    };
  }
