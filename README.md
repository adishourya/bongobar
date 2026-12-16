# bongobar

A Wayland bar, drawn on the CPU into shared-memory buffers: no GL, so it never loads the
GPU driver. Rust, one event loop, pure-Rust dependencies.

It runs on Hyprland and on other compositors with layer-shell, such as labwc, sway and river.
There is a bar on every display, made and dropped as displays come and go.
- **Workspaces.** Under Hyprland they come from its own sockets. Elsewhere they come over the
  standard ext-workspace-v1 protocol, which labwc offers since 0.8.3. That protocol doesn't say
  which workspaces have windows, so the strip shows only which one is active. Under Hyprland
  each bar highlights the workspace shown on its own display; elsewhere, the active one.
- **The roaming cat.** Under Hyprland it can find the pointer anywhere on the screen. Other
  compositors don't tell programs where the pointer is, so there it only plays with the pointer
  while the pointer is on it.
- **GNOME** has no layer-shell, so bongobar can't run there.

![The bar along the bottom of the screen: notifications and workspaces on the left, the clock in the middle, and on the right the bongo cat at its keyboard, the orange cat asleep, Wi-Fi and battery](assets/screenshots/bar.png)

![The right end of the bar, close up: the bongo cat at its keyboard with the typing speed, the orange cat curled up asleep, Wi-Fi and battery](assets/screenshots/bar-cats.png)

The orange cat roams the desktop over your windows: it sleeps, runs after the pointer, is petted
when you rub the pointer over it, and bats at the pointer once it catches up. Right-click it and
it goes to sleep in the bar, as above.

![The orange cat's four activities: asleep, running, being petted, and batting at the pointer](assets/screenshots/cat.png)

- **Workspaces** (left by default). Click one to go there; scroll to step. The active, busy and
  empty ones each have their own shape: a rounded rectangle with its length, thickness, corner
  radius, fill or outline and colour, and a label over it (the number, any text, Pac-Man, a ghost,
  the NixOS logo, or your own .svg/.png). Switching animates: the slots slide, grow and change
  colour. `[workspaces]` in the example config has looks to copy: dashes (the default), dots,
  numbers on a pill, Pac-Man, NixOS.
- **Clock** (centre by default): any `date` format; hover for the date.
- **Right by default:** the docked bongo cat with words per minute, Wi-Fi, battery and the bell.
- **Laptop keyboard switch** (`laptop_keyboard` in `[layout]`, off by default): shown while an
  external keyboard is connected. Click it to turn the laptop's own keyboard off, for resting the
  external one on top; it comes back on by itself when the last external keyboard goes, or if
  bongobar exits. It grabs the laptop keyboard's `/dev/input` devices, so it works under any
  compositor. `bongobar ipc laptop-keyboard [on|off|toggle]`.
- **Layout:** the bar runs along the top, bottom, left or right edge (`bar.position`). Any item can
  go left, centre or right (top, middle, bottom on a side bar), in any order, or be left out. On a
  side bar items stack, the clock splits over two lines and hover details show in a tooltip.
- **Frame** (`bar.frame`, off by default): a band in the bar's colour along the other three
  screen edges, rounded on the inside, so the bar and the frame ring the screen. Windows stay
  within it; clicks pass through it.
- **Notifications:** an `org.freedesktop.Notifications` server.
  - Toasts appear in the top corner on the notifications' side (`notifications.position`), and
    the centre runs the height of that side. Both sit flush against the bar and the screen edge,
    in the bar's colour, rounded only on their open corners.
  - `x-dunst-stack-tag`/`synchronous` notifications replace in place, and `int:value` draws a meter.
  - Clicking the bell (or `bongobar ipc panel`) opens the centre. Right-click it for do-not-disturb.
- **Critters:** bongo, cat, bunny, bear, frog and penguin. They bang on a keyboard on every key
  press, read from `/dev/input`, so you must be in the `input` group; the keys where the paw lands
  light up. (The drawn critters are split into body and paws, `tools/split_art.py`, so the
  keyboard goes between them; it sits behind the traced bongo cat, under its lower edge.)
  - Click the critters in a bar to set them floating on that bar's display; click again to dock
    them. Clicked in another display's bar, floating ones come over to it, and with no critters
    at all a bongo cat comes out there.
  - Drag to move; drag the corner to resize. Hover for add / dock / remove.
  - Each floats on its own display and stays there. `ipc critter add <kind> [display]` puts a
    new one on the display named (a connector, such as `HDMI-A-1`), else on the focused one; the
    add button puts it beside the one clicked. `ipc critter move <id> <display>` sends one
    elsewhere (`ipc critters list` shows the ids). While its display is unplugged it waits on the
    focused one, and goes back when the display returns.
  - Saved in `~/.local/state/bongobar/critters.json` (Caelestia's bongo.json v2 shape).

- **The cat:** an orange tabby that lives over your windows (under fullscreen ones). It naps, wakes
  to run after the pointer (or off somewhere), bats at the pointer once it catches up, and is
  petted when you rub the pointer over it; click it to wake it. Right-click it and it runs to the
  bar and sleeps there, after the critters; click it in any display's bar to let it out there
  (saved across restarts). Clicks around it reach the window
  under it. While it sleeps nothing polls; awake, it asks Hyprland where the pointer is
  (elsewhere it goes by where the pointer last was on it). `[cat]`
  in the config; its frames are `assets/roamer/`, cut from a sprite sheet by
  `tools/prep_roamer.py`.

```
bongobar                     run it (one at a time)
bongobar ipc panel [open|close]
bongobar ipc dnd | clear
bongobar ipc critters [dock|float|toggle|list]
bongobar ipc critter add <kind> [display]
bongobar ipc critter move <id> <display>
bongobar ipc cat [show|hide|toggle|wake|dock]
bongobar --snapshot out.png [clock|wifi|battery|notifs|cat|<workspace>]
                             draw the bar and the popups to PNGs, without Wayland
```

Settings live in `~/.config/bongobar/config.toml` and apply the moment you save it;
`bongobar --default-config` prints every key with its default (also `config.example.toml`).
Build with
`nix-shell --run 'cargo build --release'`. Nix: `package.nix`.

## Licence and art

bongobar is GPL-3.0 (`LICENSE`).

- The bongo cat frames (`assets/critters/bongo-*.svg`) are traced from the bongo cat in the
  [Caelestia shell](https://github.com/caelestia-dots/shell) (GPL-3.0), where bongobar began.
- The other critters and the keyboard were drawn for bongobar.
- The roaming orange cat (`assets/roamer/`) is the author's own art, cut from a sprite sheet with
  `tools/prep_roamer.py`.
- The NixOS snowflake (`assets/icons/`) is from
  [nixos-artwork](https://github.com/NixOS/nixos-artwork), CC-BY 4.0.
