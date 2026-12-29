//! Notifications as Windows itself writes them down (wpndatabase.db). Their
//! words, their sender and their time are read from there, and not by the
//! official calls: those end the program that asks on some builds of Windows
//! 11 as soon as there are three notifications. The pictures of people and
//! where a click leads are found nowhere else.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::ffi::CStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use smooth_core::{codes, toast};

use super::listener::{split_text, winrt_time_to_unix_ms};
use super::store::NotifItem;
use crate::sqlite::Db;

/// Where Windows keeps its list.
pub fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Microsoft\Windows\Notifications\wpndatabase.db"))
}

/// How large a file is and when it was last written to.
type Mark = (u64, SystemTime);

/// Of the list, and of the file what is new goes to first.
pub type Stamp = (Mark, Option<Mark>);

/// Changes whenever something is written to the list `db`, and costs next to
/// nothing to ask for.
pub fn stamp(db: &Path) -> Option<Stamp> {
    // The time in the folder lags behind, only an open file tells the real one.
    let of = |p: &Path| {
        let m = File::open(p).ok()?.metadata().ok()?;
        Some((m.len(), m.modified().ok()?))
    };
    // The second file is not always there.
    Some((of(db)?, of(&db.with_extension("db-wal"))))
}

/// Those with these numbers, as far as they are written down already. `None`
/// when the list can't be read, or looks different than expected. `name`: what
/// a sender calls itself.
pub fn read(db: &Path, ids: &[u32], name: &mut dyn FnMut(&str) -> String) -> Option<Vec<NotifItem>> {
    const ONE: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime, n.Tag FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    // Where a list has no names for them.
    const NAMELESS: &CStr = c"SELECT n.Payload, h.PrimaryId, n.ArrivalTime, '' FROM Notification n JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Id = ?1 ORDER BY n.ArrivalTime DESC LIMIT 1";
    let db = Db::open(db)?;
    let mut out = Vec::new();
    let mut named = true;
    for id in ids {
        let got = if named { db.rows(ONE, i64::from(*id)) } else { None };
        named = got.is_some();
        let row = got.or_else(|| db.rows(NAMELESS, i64::from(*id)))?.pop();
        let Some([xml, sender, at, tag]) = row.and_then(|r| <[String; 4]>::try_from(r).ok()) else { continue };
        let app = name(&sender);
        out.push(item(*id, &xml, sender, app, at.parse().unwrap_or(0), tag));
    }
    Some(out)
}

/// One from its original text. `at`: Windows' own count, as in its files. `tag`:
/// what its program calls it.
fn item(id: u32, xml: &str, aumid: String, app: String, at: i64, tag: String) -> NotifItem {
    let (title, body) = split_text(&toast::lines(xml));
    let code = codes::find(&format!("{title}\n{body}"));
    // Only kept where a click may need it: the text itself comes first.
    let tag = Some(tag).filter(|t| toast::silent(xml) && toast::tag_words(t).is_some());
    NotifItem { id, aumid, app, title, body, at_ms: winrt_time_to_unix_ms(at).max(0), face: toast::face(xml), link: toast::link(xml), code, answer: toast::wants_answer(xml), tag }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list like Windows' own, with made-up messages: (number, payload,
    /// sender, time).
    fn made_up(name: &str, all: &[(u32, &str, &str, i64)]) -> PathBuf {
        let file = std::env::temp_dir().join(format!("np-notes-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let db = Db::made_up(&file);
        let run = |sql: String| {
            let sql = std::ffi::CString::new(sql).unwrap();
            assert!(db.rows(&sql, 0).is_some(), "{sql:?}");
        };
        run("CREATE TABLE NotificationHandler (RecordId INTEGER PRIMARY KEY, PrimaryId TEXT, HandlerType TEXT)".into());
        run("CREATE TABLE Notification ([Order] INTEGER PRIMARY KEY, Id INTEGER, HandlerId INTEGER, Type TEXT, Payload BLOB, ArrivalTime INT64)".into());
        for (n, (id, xml, sender, at)) in all.iter().enumerate() {
            // The payload is kept as bytes, not as text.
            let hex: String = xml.bytes().map(|b| format!("{b:02x}")).collect();
            run(format!("INSERT INTO NotificationHandler VALUES ({n}, '{sender}', 'app:desktop')"));
            run(format!("INSERT INTO Notification VALUES ({n}, {id}, {n}, 'toast', x'{hex}', {at})"));
        }
        file
    }

    #[test]
    fn a_name_is_read_where_a_click_may_need_it_and_an_old_list_has_none() {
        let words = "<visual><binding template='ToastGeneric'><text>Hi</text></binding></visual>";
        let plain = format!("<toast>{words}</toast>");
        let link = format!("<toast activationType=\"protocol\" launch=\"https://example.com/\">{words}</toast>");
        let own = format!("<toast launch=\"open 7\">{words}</toast>");
        let all = [(1, plain.as_str(), "Chat", at(60)), (2, &link, "Chat", at(61)), (3, &own, "Chat", at(62)), (4, &plain, "Chat", at(63)), (5, &plain, "Chat", at(64))];
        let file = made_up("names", &all);
        let tags = |file: &Path| read(file, &[1, 2, 3, 4, 5], &mut |_| String::new()).unwrap().into_iter().map(|i| i.tag).collect::<Vec<_>>();
        assert_eq!(tags(&file), [None, None, None, None, None], "no such column, and all else is there");
        {
            let db = Db::made_up(&file);
            for sql in [c"ALTER TABLE Notification ADD COLUMN Tag TEXT", c"UPDATE Notification SET Tag = 'n' || Id", c"UPDATE Notification SET Tag = 'a&b' WHERE Id = 4", c"UPDATE Notification SET Tag = NULL WHERE Id = 5"] {
                assert!(db.rows(sql, 0).is_some());
            }
        }
        assert_eq!(tags(&file), [Some("n1".to_string()), None, None, None, None]);
        std::fs::remove_file(&file).unwrap();
    }

    /// 1 January 1970, as Windows counts, plus `s` seconds.
    fn at(s: i64) -> i64 {
        (11_644_473_600 + s) * 10_000_000
    }

    #[test]
    fn a_message_is_read_with_all_that_belongs_to_it() {
        let chat = r#"<toast launch="x"><visual><binding template="ToastGeneric"><image placement="appLogoOverride" hint-crop="circle" src="C:\Temp\anna.png"/><text>Anna</text><text>Lunch &amp; a walk?</text></binding></visual></toast>"#;
        let old = "<toast><visual><binding template='ToastText02'><text id='1'>Backup</text><text id='2'>Done</text></binding></visual></toast>";
        let bank = r#"<toast activationType="protocol" launch="https://example.com/a?b=1"><visual><binding template="ToastGeneric"><text>Bank</text><text>Your login code is 482 913</text></binding></visual></toast>"#;
        let file = made_up("all", &[(11, chat, "Chat.App!Main", at(60)), (12, old, "Tool", at(61)), (13, bank, "Bank.App", at(62))]);
        let mut asked = Vec::new();
        let mut name = |id: &str| {
            asked.push(id.to_string());
            format!("<{id}>")
        };
        let got = read(&file, &[11, 12, 13, 99], &mut name).unwrap();
        assert_eq!(asked, ["Chat.App!Main", "Tool", "Bank.App"]);
        assert_eq!(got.iter().map(|i| i.id).collect::<Vec<_>>(), [11, 12, 13], "one not written down yet is left out");
        let [anna, tool, bank] = &got[..] else { panic!("three of them") };
        assert_eq!((anna.app.as_str(), anna.title.as_str(), anna.body.as_str(), anna.at_ms), ("<Chat.App!Main>", "Anna", "Lunch & a walk?", 60_000));
        assert_eq!(anna.face, Some(toast::Face { path: r"C:\Temp\anna.png".into(), round: true }));
        assert_eq!((&anna.link, &anna.code), (&None, &None));
        // Templates from before Windows 10 have words too.
        assert_eq!((tool.title.as_str(), tool.body.as_str()), ("Backup", "Done"));
        assert_eq!((bank.link.as_deref(), bank.code.as_deref()), (Some("https://example.com/a?b=1"), Some("482913")));
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_list_that_looks_different_is_not_guessed_at() {
        let file = std::env::temp_dir().join(format!("np-notes-other-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        assert!(read(&file, &[1], &mut |_| String::new()).is_none(), "no list");
        assert!(stamp(&file).is_none());
        assert!(Db::made_up(&file).rows(c"CREATE TABLE Notification (Id, Words)", 0).is_some());
        assert!(read(&file, &[1], &mut |_| String::new()).is_none(), "other columns");
        assert!(stamp(&file).is_some());
        std::fs::write(&file, "no database at all, but as long as one would be".repeat(100)).unwrap();
        assert!(read(&file, &[1], &mut |_| String::new()).is_none());
        std::fs::remove_file(&file).unwrap();
    }
}
