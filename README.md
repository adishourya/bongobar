# bongobar

A bar for Hyprland, drawn on the CPU into shared-memory buffers: no GL, so it never loads the
GPU driver. Rust, one event loop, pure-Rust dependencies.

- **Workspaces** (left by default). Click one to go there; scroll to step. The active, busy and
  empty ones can each show a number, a dot, the NixOS logo, Pac-Man, a ghost, any text, or your
  own .svg/.png. The styles `numbers`, `dots`, `nixos` and `pacman` are ready-made.
- **Clock** (centre by default): any `date` format; hover for the date.
- **Right by default:** the docked bongo cat with words per minute, Wi-Fi, battery and the bell.
- **Layout:** the bar runs along the top, bottom, left or right edge (`bar.position`). Any item can
  go left, centre or right (top, middle, bottom on a side bar), in any order, or be left out. On a
  side bar items stack, the clock splits over two lines and hover details show in a tooltip.
- **Notifications:** an `org.freedesktop.Notifications` server.
  - Toasts appear top-right.
  - `x-dunst-stack-tag`/`synchronous` notifications replace in place, and `int:value` draws a meter.
  - Clicking the bell (or `bongobar ipc panel`) opens the centre. Right-click it for do-not-disturb.
- **Critters:** bongo, cat, bunny, bear, frog and penguin. They bang on a keyboard on every key
  press, read from `/dev/input`, so you must be in the `input` group; the keys where the paw lands
  light up. (The drawn critters are split into body and paws, `tools/split_art.py`, so the
  keyboard goes between them; it sits behind the traced bongo cat, under its lower edge.)
  - Click the cat in the bar to set them floating.
  - Drag to move; drag the corner to resize. Hover for add / dock / remove.
  - Saved in `~/.local/state/bongobar/critters.json` (Caelestia's bongo.json v2 shape).

```
bongobar                     run it (one at a time)
bongobar ipc panel [open|close]
bongobar ipc dnd | clear
bongobar ipc critters [dock|float|toggle]
bongobar ipc critter add <kind>
bongobar --snapshot out.png [clock|wifi|battery|notifs|cat|<workspace>]
                             draw the bar and the popups to PNGs, without Wayland
```

Settings live in `~/.config/bongobar/config.toml` and apply the moment you save it;
`bongobar --default-config` prints every key with its default (also `config.example.toml`).
Build with
`nix-shell --run 'cargo build --release'`. Nix: `package.nix`.

The NixOS snowflake (`assets/icons/`) is from [nixos-artwork](https://github.com/NixOS/nixos-artwork),
CC-BY 4.0.
