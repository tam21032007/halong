//! Games from Steam: which are installed, where, and their icons. They are read
//! from the files of Steam's own libraries, each time Start or Search opens, and
//! opened by a `steam://` link, so Steam does the rest.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::path::{Path, PathBuf};

use windows::Win32::System::Registry::HKEY_CURRENT_USER;

use super::{AppItem, registry};

/// What a game is opened with: this and its number.
pub const RUN: &str = "steam://rungameid/";
/// Libraries looked into at most.
const MOST_LIBRARIES: usize = 16;

/// The number of the game that `id` opens, when it is nothing but that.
pub fn game_of(id: &str) -> Option<&str> {
    id.strip_prefix(RUN).filter(|n| (1..=20).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The values of `key` in one of Valve's text files (`"key" "value"`).
fn values<'a>(text: &'a str, key: &str) -> Vec<&'a str> {
    let pair = |l: &'a str| {
        let mut q = l.split('"').skip(1).step_by(2);
        Some((q.next()?, q.next()?))
    };
    text.lines().filter_map(pair).filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v).collect()
}

/// Where Steam itself is.
fn root() -> Option<PathBuf> {
    let path = registry::text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")?;
    (!path.is_empty()).then(|| PathBuf::from(path.replace('/', "\\")))
}

/// The folders games are in: Steam's own, and those on other drives.
fn libraries(root: &Path) -> Vec<PathBuf> {
    let mut out = vec![root.to_path_buf()];
    if let Ok(t) = std::fs::read_to_string(root.join(r"steamapps\libraryfolders.vdf")) {
        out.extend(values(&t, "path").into_iter().map(|p| PathBuf::from(p.replace("\\\\", "\\"))));
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.to_string_lossy().trim_end_matches('\\').to_lowercase()));
    out.truncate(MOST_LIBRARIES);
    out
}

/// What is in the file Steam keeps for a game: its number, name and folder.
fn manifest(text: &str) -> Option<(&str, &str, Option<&str>)> {
    let one = |key| values(text, key).first().copied().filter(|v| !v.is_empty());
    // A folder's name, not a way out of the library.
    let folder = one("installdir").filter(|d| !d.contains(['\\', '/', ':']) && *d != ".." && *d != ".");
    Some((one("appid")?, one("name")?, folder))
}

/// The installed games.
pub fn games() -> Vec<AppItem> {
    let Some(root) = root() else { return Vec::new() };
    let mut out: Vec<AppItem> = Vec::new();
    for library in libraries(&root) {
        for f in std::fs::read_dir(library.join("steamapps")).into_iter().flatten().flatten() {
            let file = f.file_name();
            let file = file.to_string_lossy();
            if !(file.starts_with("appmanifest_") && file.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(f.path()) else { continue };
            let Some((number, name, _)) = manifest(&text) else { continue };
            let id = format!("{RUN}{number}");
            // Parts that games share are no games.
            if game_of(&id).is_some() && !name.starts_with("Steamworks") && !out.iter().any(|a| a.id == id) {
                out.push(AppItem { name: name.to_string(), id });
            }
        }
    }
    out
}

/// `apps` with the games that aren't among them yet: one with a shortcut in the
/// Start menu is there once.
pub fn with_games(mut apps: Vec<AppItem>, games: Vec<AppItem>) -> Vec<AppItem> {
    // The shortcut and the file can differ in punctuation or spaces.
    let same = |a: &AppItem, g: &AppItem| if game_of(&a.id).is_some() { a.id == g.id } else { a.name == g.name };
    for g in games {
        if !apps.iter().any(|a| same(a, &g)) {
            apps.push(g);
        }
    }
    apps
}

/// The library a game is in, and the text of its file.
fn read(id: &str) -> Option<(PathBuf, String)> {
    let number = game_of(id)?;
    libraries(&root()?).into_iter().find_map(|l| {
        let text = std::fs::read_to_string(l.join(format!(r"steamapps\appmanifest_{number}.acf"))).ok()?;
        Some((l, text))
    })
}

/// What the game `id` is called.
pub fn name_of(id: &str) -> Option<String> {
    let (_, text) = read(id)?;
    manifest(&text).map(|(_, name, _)| name.to_string())
}

/// The folder the game `id` is in.
pub fn folder(id: &str) -> Option<PathBuf> {
    let (library, text) = read(id)?;
    Some(library.join(r"steamapps\common").join(manifest(&text)?.2?))
}

/// The picture Steam keeps of a game, by its number, else Steam's own program.
pub fn icon_file(number: &str) -> Option<PathBuf> {
    let root = root()?;
    let cache = root.join(r"appcache\librarycache");
    // A newer Steam keeps the square one under a name of 40 letters.
    let square = |p: &PathBuf| p.extension().is_some_and(|e| e == "jpg") && p.file_stem().is_some_and(|s| s.len() == 40);
    let newer = std::fs::read_dir(cache.join(number)).into_iter().flatten().flatten().map(|f| f.path()).find(square);
    let older = cache.join(format!("{number}_icon.jpg"));
    newer.or_else(|| older.exists().then_some(older)).or_else(|| Some(root.join("steam.exe")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "\"AppState\"\n{\n\t\"appid\"\t\t\"322170\"\n\t\"name\"\t\t\"Geometry Dash\"\n\t\"installdir\"\t\t\"Geometry Dash\"\n}";

    #[test]
    fn a_games_file_says_its_number_name_and_folder() {
        assert_eq!(manifest(FILE), Some(("322170", "Geometry Dash", Some("Geometry Dash"))));
        assert_eq!(manifest(&FILE.replace("\"installdir\"\t\t\"Geometry Dash", "\"installdir\"\t\t\"..")).unwrap().2, None, "it stays in its library");
        assert_eq!(manifest("\"AppState\"\n{\n}"), None);
        assert_eq!(values("\"path\"\t\t\"D:\\\\Games\"\nx\n\"\n\"path\"", "PATH"), ["D:\\\\Games"]);
    }

    #[test]
    fn only_a_games_link_is_a_game() {
        assert_eq!(game_of("steam://rungameid/322170"), Some("322170"));
        for no in ["steam://rungameid/", "steam://rungameid/1/../x", "steam://rungameid/12a", "steam://uninstall/1", "322170", "steam://rungameid/123456789012345678901"] {
            assert_eq!(game_of(no), None, "{no}");
        }
    }

    #[test]
    fn a_game_with_a_shortcut_is_there_once() {
        let app = |name: &str, id: &str| AppItem { name: name.into(), id: id.into() };
        let apps = vec![app("Portal", "steam://rungameid/400"), app("Loop Hero", "SomeOther.Id"), app("Notes", "n")];
        let games = vec![app("Portal ™", "steam://rungameid/400"), app("Loop Hero", "steam://rungameid/1282730"), app("Hades", "steam://rungameid/1145360")];
        let all = with_games(apps, games);
        assert_eq!(all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Portal", "Loop Hero", "Notes", "Hades"]);
    }

    /// Live check (run with --ignored): how many there are, never which.
    #[test]
    #[ignore = "reads Steam's libraries"]
    fn live_games_are_found() {
        let all = games();
        println!("{} games, {} with a folder, {} with a name", all.len(), all.iter().filter(|g| folder(&g.id).is_some_and(|f| f.is_dir())).count(), all.iter().filter(|g| name_of(&g.id).is_some()).count());
    }
}
