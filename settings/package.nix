# Nix package of the settings, apart from the bar's as GPUI brings Vulkan and hundreds of crates; by
# hand: nix-build -E '(import <nixpkgs> {}).callPackage ./settings/package.nix {}'
# GPUI needs Rust 1.100 or later: with an older nixpkgs, pass a rustPlatform that has it.
{
  lib, rustPlatform, pkg-config, makeWrapper,
  fontconfig, freetype, libxkbcommon, wayland, libxcb, libx11, vulkan-loader, libglvnd, zlib, expat,
  swaybg, wlr-randr, wireplumber, pipewire,
}:

let
  libs = [ fontconfig freetype libxkbcommon wayland libxcb libx11 vulkan-loader libglvnd zlib expat ];
in
rustPlatform.buildRustPackage {
  pname = "dials";
  version = "0.1.0";

  src = lib.fileset.toSource {
    root = ../.;
    # The bar's config.example.toml says what its settings are when its file doesn't.
    fileset = lib.fileset.unions [ ../config.example.toml ./Cargo.toml ./Cargo.lock ./build.rs ./src ./assets ];
  };
  sourceRoot = "source/settings";
  cargoLock = {
    lockFile = ./Cargo.lock;
    allowBuiltinFetchGit = true; # GPUI and its git dependencies, each pinned in Cargo.lock
  };

  nativeBuildInputs = [ pkg-config makeWrapper rustPlatform.bindgenHook ];
  buildInputs = libs;

  # Wayland, Vulkan and friends are opened by name at run time: build.rs writes where they are
  # into the binary, and patchelf would take that out again.
  RUNTIME_LIBS = lib.makeLibraryPath libs;
  dontPatchELF = true;

  postInstall = ''
    install -Dm644 assets/dials.svg $out/share/icons/hicolor/scalable/apps/dials.svg
    install -Dm644 assets/dials.desktop $out/share/applications/dials.desktop
    wrapProgram $out/bin/dials --suffix PATH : ${lib.makeBinPath [ swaybg wlr-randr wireplumber pipewire ]}
  '';

  meta = {
    description = "Settings for a Hyprland desktop: Wi-Fi, sound, wallpapers and bongobar";
    mainProgram = "dials";
    license = lib.licenses.gpl3Only;
    platforms = lib.platforms.linux;
  };
}
