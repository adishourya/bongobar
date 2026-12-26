//! A program from its window class: its name and the extra actions its .desktop file lists ("New
//! Window"). Without a file, the class itself is the name.

use std::path::PathBuf;

#[derive(Default, Clone, PartialEq, Debug)]
pub struct Program {
    pub name: String,
    /// (what it's called, the command)
    pub actions: Vec<(String, String)>,
}

pub fn of(class: &str) -> Program {
    if class.is_empty() || class.contains('/') {
        return Program::default();
    }
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
    let dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    let files = [format!("{class}.desktop"), format!("{}.desktop", class.to_lowercase())];
    home.into_iter()
        .chain(dirs.split(':').map(PathBuf::from))
        .flat_map(|d| files.iter().map(move |f| d.join("applications").join(f)))
        .find_map(|p| parse(&std::fs::read_to_string(p).ok()?))
        .unwrap_or_else(|| Program { name: short(class).to_string(), actions: Vec::new() })
}

/// A group's untranslated key
fn key<'a>(file: &'a str, group: &str, key: &str) -> Option<&'a str> {
    file.lines()
        .skip_while(|l| l.trim() != group)
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('='))
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn parse(file: &str) -> Option<Program> {
    let name = key(file, "[Desktop Entry]", "Name")?.to_string();
    let actions = key(file, "[Desktop Entry]", "Actions")
        .unwrap_or("")
        .split(';')
        .filter_map(|id| {
            let group = format!("[Desktop Action {}]", id.trim());
            Some((key(file, &group, "Name")?.to_string(), command(key(file, &group, "Exec")?)))
        })
        .collect();
    Some(Program { name, actions })
}

/// An Exec line without its field codes (%U and the like: there are no files to open)
fn command(exec: &str) -> String {
    let mut out = String::new();
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        match c {
            '%' => {
                if it.next() == Some('%') {
                    out.push('%');
                }
            }
            c => out.push(c),
        }
    }
    out.trim().to_string()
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
    fn names_and_actions() {
        let f = "[Desktop Entry]\nName[de]=Dateien\nName=Files\nExec=nautilus\nActions=new;gone;\n\n[Desktop Action new]\nName=New Window\nExec=nautilus --new %U\n";
        let p = parse(f).unwrap();
        assert_eq!(p.name, "Files");
        assert_eq!(p.actions, vec![("New Window".to_string(), "nautilus --new".to_string())]);
        assert_eq!(parse("[Desktop Entry]\nExec=x\n[Desktop Action new]\nName=New Window\n"), None);
        assert_eq!(command("a --at=50%% %f"), "a --at=50%");
        assert_eq!(short("org.gnome.Nautilus"), "Nautilus");
        assert_eq!(short("gimp-2.10"), "gimp-2.10");
        assert_eq!(of(""), Program::default());
    }
}
