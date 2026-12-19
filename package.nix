# Nix package; ~/root_nix_files takes this repo as a flake input (flake = false) and runs it as a
# systemd user service with home-manager. Pure Rust: no system libraries to link.
{ lib, rustPlatform, makeWrapper, fontconfig, networkmanager, curl, unzip }:

rustPlatform.buildRustPackage {
  pname = "bongobar";
  version = "0.1.0";
  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  nativeBuildInputs = [ makeWrapper ];

  # fc-match finds the font; nmcli names the Wi-Fi network on hover; curl and unzip fetch the
  # sound packs [sounds] download lists
  postInstall = ''
    wrapProgram $out/bin/bongobar --prefix PATH : ${lib.makeBinPath [ fontconfig networkmanager curl unzip ]}
  '';

  meta = {
    description = "A Hyprland bar drawn on the CPU: workspaces, clock, bongo cat, Wi-Fi, battery, notifications";
    mainProgram = "bongobar";
    license = lib.licenses.gpl3Only;
    platforms = lib.platforms.linux;
  };
}
