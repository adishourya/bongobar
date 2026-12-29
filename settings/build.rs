//! Wayland, Vulkan and friends are opened at run time by name. On NixOS there's no global
//! place to find them, so `shell.nix` says where they are and the binary remembers.
fn main() {
    println!("cargo:rerun-if-env-changed=RUNTIME_LIBS");
    if let Ok(dirs) = std::env::var("RUNTIME_LIBS") {
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{dirs}");
    }
}
