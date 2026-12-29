#!/bin/sh
# Builds dials and installs it to ~/.local/bin. On NixOS its libraries are held by a GC root,
# for `nix-collect-garbage` to leave them.
set -e
cd "$(dirname "$0")"
bin=$HOME/.local/bin
if [ -e /etc/NIXOS ]; then
    nix-shell shell.nix --run 'cargo build --release -p dials'
    roots=${XDG_STATE_HOME:-$HOME/.local/state}/dials/libs
    mkdir -p "$roots"
    find "$roots" -type l -delete
    for lib in $(nix-shell shell.nix --run 'echo "$RUNTIME_LIBS"' | tr ':' ' '); do
        path=${lib%/lib}
        nix-store --realise "$path" --add-root "$roots/$(basename "$path")" >/dev/null
    done
else
    cargo build --release -p dials
fi
mkdir -p "$bin"
# In place of the running one, which keeps its own copy.
cp target/release/dials "$bin/dials.new"
mv "$bin/dials.new" "$bin/dials"
data=${XDG_DATA_HOME:-$HOME/.local/share}
install -Dm644 assets/dials.desktop "$data/applications/dials.desktop"
install -Dm644 assets/dials.svg "$data/icons/hicolor/scalable/apps/dials.svg"
echo "installed $bin/dials"
