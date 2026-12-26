//! A program's name from its window class: the Name of its .desktop file, else the class itself.

use std::path::PathBuf;

pub fn of(class: &str) -> String {
    if class.is_empty() || class.contains('/') {
        return String::new();
    }
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let files = [format!("{class}.desktop"), format!("{}.desktop", class.to_lowercase())];
    home.into_iter()
        .chain(dirs.split(':').map(PathBuf::from))
        .flat_map(|d| files.iter().map(move |f| d.join("applications").join(f)))
        .find_map(|p| desktop_name(&std::fs::read_to_string(p).ok()?))
        .unwrap_or_else(|| short(class).to_string())
}

/// The untranslated Name in the [Desktop Entry] group (not an action's)
fn desktop_name(file: &str) -> Option<String> {
    file.lines()
        .skip_while(|l| l.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix("Name")?.trim_start().strip_prefix('='))
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
}

/// The last part of a reverse-DNS class (org.gnome.Nautilus), any other class whole
fn short(class: &str) -> &str {
    match class.rsplit_once('.') {
        Some((rest, last)) if rest.contains('.') && !last.is_empty() => last,
        _ => class,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let f = "[Desktop Entry]\nName[de]=Dateien\nName=Files\nExec=nautilus\n[Desktop Action new]\nName=New Window\n";
        assert_eq!(desktop_name(f).as_deref(), Some("Files"));
        assert_eq!(desktop_name("[Desktop Entry]\nExec=x\n[Desktop Action new]\nName=New Window\n"), None);
        assert_eq!(short("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(short("gimp-2.10"), "gimp-2.10");
        assert_eq!(of(""), "");
    }
}
