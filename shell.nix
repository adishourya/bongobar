# Build environment: `nix-shell --run 'cargo build --release'`. Everything bongobar links is pure
# Rust (no GTK, no GL), so the shell only needs the toolchain.
{ pkgs ? import <nixpkgs> { } }:
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ cargo rustc clippy rustfmt rust-analyzer ];
}
