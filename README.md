# bongobar

A bar for Hyprland, drawn on the CPU into shared-memory buffers: no GL, so it never loads the
GPU driver. Rust, one event loop, pure-Rust dependencies.

- **Left:** workspaces 1–10 (occupied, active). Click one to go there; scroll to step.
- **Centre:** the time (hover for the date).
- **Right:** the docked bongo cat with words per minute, Wi-Fi, battery and the bell.
- **Notifications:** an `org.freedesktop.Notifications` server.
  - Toasts appear top-right.
  - `x-dunst-stack-tag`/`synchronous` notifications replace in place, and `int:value` draws a meter.
  - Clicking the bell (or `bongobar ipc panel`) opens the centre. Right-click it for do-not-disturb.
- **Critters:** bongo, cat, bunny, bear, frog and penguin. They bang on every key press, read from
  `/dev/input`, so you must be in the `input` group.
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
