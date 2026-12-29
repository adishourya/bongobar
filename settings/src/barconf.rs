//! The bar's settings file, config.toml: read and changed in place, so its comments, its order and
//! whatever else is in it stay. The bar notices each save by itself.

use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, Table, Value};

/// The bar's own list of its settings, with what they are when the file doesn't say.
const USUAL: &str = include_str!("../../config.example.toml");

pub const SIDES: [&str; 3] = ["left", "centre", "right"];

pub fn path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map_or_else(|| crate::wall::home("~/.config"), PathBuf::from).join("bongobar/config.toml")
}

pub struct Conf {
    doc: DocumentMut,
    usual: DocumentMut,
}

/// The item's one name, of those the bar takes.
pub fn plain(item: &str) -> &str {
    match item {
        "workspace" => "workspaces",
        "time" => "clock",
        "cat" | "bongo" => "critters",
        "network" => "wifi",
        "bell" => "notifications",
        "laptop-keyboard" => "laptop_keyboard",
        i => i,
    }
}

impl Conf {
    pub fn parse(text: &str) -> Result<Conf, String> {
        let doc = text.parse::<DocumentMut>().map_err(|e| e.to_string())?;
        Ok(Conf { doc, usual: USUAL.parse().expect("config.example.toml") })
    }

    pub fn load() -> Result<Conf, String> {
        match std::fs::read_to_string(path()) {
            Ok(t) => Conf::parse(&t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Conf::parse(""),
            Err(e) => Err(e.to_string()),
        }
    }

    fn get(&self, section: &str, key: &str) -> Option<&Item> {
        let of = |d: &'_ DocumentMut| d.get(section).and_then(|s| s.get(key)).is_some();
        if of(&self.doc) { self.doc.get(section)?.get(key) } else { self.usual.get(section)?.get(key) }
    }

    pub fn number(&self, section: &str, key: &str) -> f64 {
        self.get(section, key).and_then(|i| i.as_float().or(i.as_integer().map(|n| n as f64))).unwrap_or(0.0)
    }

    pub fn flag(&self, section: &str, key: &str) -> bool {
        self.get(section, key).and_then(Item::as_bool).unwrap_or(false)
    }

    pub fn text(&self, section: &str, key: &str) -> String {
        self.get(section, key).and_then(Item::as_str).unwrap_or("").to_string()
    }

    pub fn list(&self, section: &str, key: &str) -> Vec<String> {
        self.get(section, key).and_then(Item::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
    }

    /// Changes one setting, leaving the comment beside it.
    pub fn set(&mut self, section: &str, key: &str, to: impl Into<Value>) {
        let mut to = to.into();
        let table = self.doc.entry(section).or_insert_with(|| {
            let mut t = Table::new();
            t.decor_mut().set_prefix("\n");
            Item::Table(t)
        });
        let Some(table) = table.as_table_like_mut() else { return };
        match table.get_mut(key).and_then(Item::as_value_mut) {
            Some(old) => {
                *to.decor_mut() = old.decor().clone();
                *old = to;
            }
            None => drop(table.insert(key, Item::Value(to))),
        }
    }

    pub fn set_number(&mut self, section: &str, key: &str, to: f64) {
        // Pixels and counts are whole; only a share, such as the glass's, isn't.
        if to.fract().abs() < 1e-6 { self.set(section, key, to as i64) } else { self.set(section, key, (to * 100.0).round() / 100.0) }
    }

    pub fn set_list(&mut self, section: &str, key: &str, to: &[String]) {
        self.set(section, key, to.iter().map(String::as_str).collect::<Array>());
    }

    /// The side an item is on, and its place there.
    pub fn place(&self, item: &str) -> Option<(usize, usize)> {
        SIDES.iter().enumerate().find_map(|(s, side)| Some((s, self.list("layout", side).iter().position(|i| plain(i) == item)?)))
    }

    /// Puts an item last on a side; none takes it off the bar.
    pub fn put(&mut self, item: &str, side: Option<usize>) {
        for (i, s) in SIDES.iter().enumerate() {
            let had = self.list("layout", s);
            let mut now: Vec<String> = had.iter().filter(|i| plain(i) != item).cloned().collect();
            if side == Some(i) {
                now.push(item.into());
            }
            if now != had {
                self.set_list("layout", s, &now);
            }
        }
    }

    /// Swaps an item with the one before or after it.
    pub fn shift(&mut self, item: &str, later: bool) {
        let Some((side, at)) = self.place(item) else { return };
        let mut all = self.list("layout", SIDES[side]);
        let to = if later { at + 1 } else { at.wrapping_sub(1) };
        if to < all.len() {
            all.swap(at, to);
            self.set_list("layout", SIDES[side], &all);
        }
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_to(path())
    }

    fn save_to(&self, path: PathBuf) -> Result<(), String> {
        // The file itself, where a dotfiles repository has a link to it.
        let real = std::fs::canonicalize(&path).unwrap_or(path);
        let dir = real.parent().ok_or("no folder")?;
        let tell = |e: std::io::Error| format!("{}: {e}", real.display());
        std::fs::create_dir_all(dir).map_err(tell)?;
        // Whole or not at all: the bar may be reading it.
        let new = dir.join(format!(".config.toml.{}", std::process::id()));
        let done = std::fs::write(&new, self.doc.to_string())
            .and_then(|()| std::fs::metadata(&real).map_or(Ok(()), |m| std::fs::set_permissions(&new, m.permissions())))
            .and_then(|()| std::fs::rename(&new, &real));
        done.map_err(|e| { let _ = std::fs::remove_file(&new); tell(e) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINE: &str = "# mine\nfont = \"X\"\n\n[bar]\nheight = 42  # tall\n# width = 3\n\n[layout]\nleft = [\"window\"]\nright = [\"critters\", \"wifi\", \"bell\"] # the rest\n";

    #[test]
    fn a_change_leaves_the_rest() {
        let mut c = Conf::parse(MINE).unwrap();
        c.set_number("bar", "height", 40.0);
        assert_eq!(c.doc.to_string(), MINE.replace("42", "40"));
        c.set_number("bar", "glass_opacity", 0.55);
        c.set("clock", "date_on_hover", false);
        let text = c.doc.to_string();
        assert!(text.contains("glass_opacity = 0.55\n") && text.ends_with("\n[clock]\ndate_on_hover = false\n"), "{text}");
        assert!(text.contains("# width = 3"));
    }

    #[test]
    fn says_the_usual_when_the_file_does_not() {
        let c = Conf::parse(MINE).unwrap();
        assert_eq!((c.number("bar", "height"), c.number("bar", "padding"), c.number("bar", "glass_opacity")), (42.0, 8.0, 0.65));
        assert!(c.list("caffeine", "programs").contains(&"claude".to_string()));
        assert_eq!(c.list("layout", "centre"), ["clock"]);
    }

    #[test]
    fn moves_items() {
        let mut c = Conf::parse(MINE).unwrap();
        assert_eq!(c.place("notifications"), Some((2, 2)));
        c.shift("notifications", false);
        assert_eq!(c.list("layout", "right"), ["critters", "bell", "wifi"]);
        c.shift("critters", false);
        c.shift("wifi", true);
        assert_eq!(c.list("layout", "right"), ["critters", "bell", "wifi"], "at the ends already");
        c.put("wifi", Some(0));
        c.put("notifications", None);
        assert_eq!((c.list("layout", "left"), c.list("layout", "right")), (vec!["window".into(), "wifi".into()], vec!["critters".into()]));
        assert_eq!(c.place("notifications"), None);
        assert!(c.doc.to_string().contains("right = [\"critters\"] # the rest"));
    }

    #[test]
    fn saves_through_a_link() {
        let dir = std::env::temp_dir().join(format!("dials-conf-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("dotfiles")).unwrap();
        let (real, link) = (dir.join("dotfiles/config.toml"), dir.join("config.toml"));
        std::fs::write(&real, MINE).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let mut c = Conf::parse(MINE).unwrap();
        c.set_number("bar", "height", 40.0);
        c.save_to(link.clone()).unwrap();
        assert!(link.is_symlink(), "still a link");
        assert_eq!(std::fs::read_to_string(&real).unwrap(), MINE.replace("42", "40"));
        assert_eq!(std::fs::read_dir(dir.join("dotfiles")).unwrap().count(), 1, "nothing left beside it");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_broken_file_is_left_alone() {
        assert!(Conf::parse("[bar\n").is_err());
    }
}
