# The system libraries GPUI links to (and opens at run time), for building on NixOS:
#   nix-shell --run 'cargo build --release -p dials'
# Rust itself comes from outside (rustup).
{ pkgs ? (builtins.getFlake "nixpkgs").legacyPackages.${builtins.currentSystem} }:
let
  libs = with pkgs; [ fontconfig freetype libxkbcommon wayland libxcb libx11 vulkan-loader libglvnd zlib expat ];
in
pkgs.mkShell {
  nativeBuildInputs = [ pkgs.pkg-config pkgs.rustPlatform.bindgenHook ];
  buildInputs = libs;
  # build.rs writes it into the binary, so it runs outside this shell too.
  RUNTIME_LIBS = pkgs.lib.makeLibraryPath libs;
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath libs;
}
