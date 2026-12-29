# dials, bongobar's settings

A settings window for a Hyprland desktop, on GPUI: Wi-Fi (university networks too), sound, a
wallpaper for each display, and bongobar itself. Its colours and font are the bar's.

```
dials [network|sound|wallpaper|bongobar]   open the settings, at a page
dials toggle [PAGE]               open them, or close them if they're open
dials restore                     draw the wallpapers chosen last (for login)
```

Keys: `1` to `4` or `Tab` change page, `Enter` connects, `Esc` closes.

| Page | Talks to | Keeps |
|---|---|---|
| Network | NetworkManager, over D-Bus | NetworkManager's own profiles and passwords |
| Sound | PipeWire (`pw-dump`, `wpctl`, `pw-metadata`) | WirePlumber remembers |
| Wallpaper | `swaybg`, `wlr-randr` | `~/.config/dials/wallpapers.json`, by the display's make, model and serial |
| Bongobar | its `config.toml`, changed in place (comments stay), and `bongobar ipc` | the bar applies each change at once |

**University Wi-Fi:** PEAP, TTLS, PWD or a certificate (.p12). A certificate in your home folder
makes the network yours alone, as only then does NetworkManager (1.56 or later) read the file for
wpa_supplicant, which can't see home folders. A sign-in that fails leaves the saved one as it was.

## Build

`./install.sh` puts it in `~/.local/bin`; `package.nix` is the Nix package. GPUI needs
Rust 1.100 or later, and Vulkan.

```sh
nix-shell --run 'cargo test'
nix-shell --run 'cargo test -- --ignored'   # has NetworkManager take test profiles, in memory only
nix-shell --run 'cargo run --features snap -- --snap out.png network --form'   # a picture of it
```
