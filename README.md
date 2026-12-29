# bongobar

A Wayland bar, drawn on the CPU into shared-memory buffers: no GL, so it never loads the
GPU driver. Rust, one event loop, pure-Rust dependencies.

It runs on Hyprland and on other compositors with layer-shell, such as labwc, sway and river.
There is a bar on every display, made and dropped as displays come and go.
- **Workspaces.** Under Hyprland they come from its own sockets. Elsewhere they come over the
  standard ext-workspace-v1 protocol, which labwc offers since 0.8.3. That protocol doesn't say
  which workspaces have windows, so the strip shows only which one is active. Under Hyprland
  each bar highlights the workspace shown on its own display; elsewhere, the active one.
- **GNOME** has no layer-shell, so bongobar can't run there.

![The bar along the bottom of the screen: workspaces on the left, the clock in the middle, and on the right the tabby at its keyboard, Wi-Fi, battery and the bell](assets/screenshots/bar.png)

![The right end of the bar, close up: the tabby slamming its keyboard, with the typing speed, Wi-Fi and battery](assets/screenshots/bar-tabby.png)

The tabby sits at its keyboard, in the bar or floating over your windows. It taps along as you
type, slams and bangs when you type fast, naps when you stop, and purrs when you rub the pointer
over it.

![The tabby's three rows: asleep, being petted, and typing (alert, tap, tap, SLAM, BANG)](assets/screenshots/tabby.png)

- **Workspaces** (left by default). Click one to go there; scroll to step. The active, busy and
  empty ones each have their own shape: a rounded rectangle with its length, thickness, corner
  radius, fill or outline and colour, and a label over it (the number, any text, Pac-Man, a ghost,
  the NixOS logo, or your own .svg/.png). Switching animates: the slots slide, grow and change
  colour. `[workspaces]` in the example config has looks to copy: dashes (the default), dots,
  numbers on a pill, Pac-Man, NixOS.
  Under Hyprland each display's workspaces sit in a pill of their own, labelled with the display's
  name, as the workspace rules assign them (`split`); the pills are equally long.
- **Focused window** (`window` in `[layout]`, off by default): its program's name, from its
  `.desktop` file. Click it for a menu: the program's own actions from that file (New Window, ...),
  then float, fullscreen, move to another display or workspace, and close. Hyprland only.
- **Clock** (centre by default): any `date` format; hover for the date.
- **Right by default:** the docked tabby with words per minute, Wi-Fi, battery and the bell.
- **Laptop keyboard switch** (`laptop_keyboard` in `[layout]`, off by default): shown while an
  external keyboard is connected. Click it to turn the laptop's own keyboard off, for resting the
  external one on top; it comes back on by itself when the last external keyboard goes, or if
  bongobar exits. It grabs the laptop keyboard's `/dev/input` devices, so it works under any
  compositor. `bongobar ipc laptop-keyboard [on|off|toggle]`.
- **Light mode** (`bar.mode`): dark, light, or by the wallpaper (the default), display by display,
  so a bar over a light picture is light. `[light]` has its colours. The settings window works out
  how bright the wallpapers it draws are; another wallpaper program can say so too
  (`src/wallpaper.rs`), else the bar stays dark.
- **Caffeine** (`caffeine` in `[layout]`, off by default): a cup that keeps the laptop from going
  to sleep, with the lid closed too. Click it to stay awake; the screen then stays on as well. The
  programs in `[caffeine] programs` turn it on by themselves while they run, and Claude Code while
  it works (not while it waits for you); the screen still locks and goes off then. Hover the cup
  for the process ids that keep it on, right-click it for the list and to turn the automatic part
  off. It holds logind's `sleep` and `handle-lid-switch` locks (`systemd-inhibit --list` shows them).
- **Settings** (`settings` in `[layout]`, off by default): opens the settings window, and clicking
  the Wi-Fi icon opens it at Wi-Fi. It does Wi-Fi (university networks too), sound, a wallpaper per
  display, and bongobar's own settings: what's on the bar and where, its look, caffeine, the tabby.
  It's a program of its own, `dials`, in [`settings/`](settings/README.md), as it draws with GPUI
  on the GPU; the bar works without it. `[click]` says which commands the two icons run.
- **Layout:** the bar runs along the top or bottom edge (`bar.position`). Any item can go left,
  centre or right, in any order, or be left out.
- **Frame** (`bar.frame`, off by default): a band in the bar's colour along the other three
  screen edges, rounded on the inside, so the bar and the frame ring the screen. Windows stay
  within it; clicks pass through it. The workspaces move to its sides
  (`workspaces.on_frame`): the first display's down the left, an external one's down the right, a
  line from the bar to the far edge. Click and scroll there as in the bar.
- **Glass** (`bar.glass`, off by default): the bar and the frame are see-through while their
  display's workspace has no windows, and turn solid when one opens. A layer rule in Hyprland's
  config frosts it (in the example config). Hyprland only.
- **Notifications:** an `org.freedesktop.Notifications` server.
  - Toasts appear in the top corner on the notifications' side (`notifications.position`), and
    the centre runs the height of that side. Both sit flush against the bar and the screen edge,
    in the bar's colour, rounded only on their open corners.
  - `x-dunst-stack-tag`/`synchronous` notifications replace in place, and `int:value` draws a meter.
  - Clicking the bell (or `bongobar ipc panel`) opens the centre. Right-click it for do-not-disturb.
- **The tabby:** an orange tabby at a keyboard. It hears every key press, read from
  `/dev/input`, so you must be in the `input` group. Below `slam_wpm` (25 words a minute) it
  taps with one paw, then the other; from it, a SLAM and a BANG. After `nap_after` seconds
  without a key it falls asleep, and a key wakes it. Rub the pointer over it, in the bar or
  floating, and it is petted.
  - Click the tabby in a bar to set it floating on that bar's display; click again to dock it.
    Clicked in another display's bar, floating ones come over to it, and with none at all a tabby
    comes out there.
  - Drag to move; drag the corner to resize. Hover for switch sounds on/off / dock / remove
    (`ipc critter add` makes another tabby).
  - Each floats on its own display and stays there. `ipc critter add [display]` puts a new one
    on the display named (a connector, such as `HDMI-A-1`), else on the focused one; the add
    button puts it beside the one clicked. `ipc critter move <id> <display>` sends one elsewhere
    (`ipc critters list` shows the ids). While its display is unplugged it waits on the focused
    one, and goes back when the display returns.
  - Saved in `~/.local/state/bongobar/critters.json` (Caelestia's bongo.json v2 shape). The
    bongo cat and the other critters of earlier versions come back as tabbies.
  - Its frames are `assets/tabby/`, cut from `assets/tabby/sheet.png` by `tools/prep_tabby.py`.
  - It moves smoothly between its frames (`smooth`, on by default): paws ease down and up, petting
    eases from stroke to stroke, and it breathes in a slow continuous loop. While typing or
    petting it draws at the display's own rate (`max_fps = 0`), asleep at `sleep_fps` (30).
    Breathing morphs between frames along their motion (`assets/tabby/flow.bin`, made by
    `uv run --project tools/flow tools/prep_flow.py`); the hand and paws crossfade.
    `bongobar --tabby-sheet out.png [width] [steps]` draws every in-between, to check them.
- **Switch sounds** (off by default): a mechanical keyboard's sound on every key press and
  release, from [Mechvibes](https://mechvibes.com) sound packs (silent, tactile, clicky,
  thocky...), classic or v2. Packs live in `~/.local/share/bongobar/sounds/`, each a folder with
  its `config.json` and audio; none come with bongobar. `[sounds] download` fetches them when
  missing: `"all"` (Mechvibes' 11 keyboard packs, ~18 MB, from its MIT repository at a fixed
  commit), some by name, or `https://` links to zips of other packs (needs curl and unzip, which
  the Nix package brings). Click the speaker on a floating tabby to turn sound on and off;
  right-click it to pick a pack (remembered across restarts). Played over PulseAudio's protocol
  (PipeWire answers it) in pure Rust; the stream closes after 30 s without a key. A typical pack
  takes 1–3 MB while on. Only the sound player learns which key was pressed.
  `bongobar --sound-test <pack> out.wav [text]` types text into a WAV, to try a pack silently.

```
bongobar                     run it (one at a time)
bongobar settings [network|sound|wallpaper|bongobar]
bongobar ipc panel [open|close]
bongobar ipc dnd | clear
bongobar ipc sound [on|off|toggle|packs|pack <folder>]
bongobar ipc critters [dock|float|toggle|list]
bongobar ipc caffeine [on|off|toggle|status|auto [on|off]]
bongobar ipc critter add [display]
bongobar ipc critter move <id> <display>
bongobar --snapshot out.png [clock|wifi|battery|notifs|cat|displays|glass|<workspace>]
                             draw the bar and the popups to PNGs, without Wayland
```

Settings live in `~/.config/bongobar/config.toml` and apply the moment you save it;
`bongobar --default-config` prints every key with its default (also `config.example.toml`).
Build with
`nix-shell --run 'cargo build --release'`. Nix: `package.nix`, and `settings/package.nix`
for the settings window.

## Licence and art

bongobar is GPL-3.0 (`LICENSE`).

- The tabby (`assets/tabby/`) is the author's own art, cut from its sprite sheet with
  `tools/prep_tabby.py`.
- The NixOS snowflake (`assets/icons/`) is from
  [nixos-artwork](https://github.com/NixOS/nixos-artwork), CC-BY 4.0.
