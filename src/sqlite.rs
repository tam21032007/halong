//! Reading the databases of other programs with the SQLite that comes with
//! Windows: read only, and loaded the first time somebody asks, as most starts
//! of this program never need it.
//!
//! From Smooth (GPL-3.0-only), changed since.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::mem::transmute;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{s, w};

const READONLY: c_int = 1;
const ROW: c_int = 100;
const DONE: c_int = 101;

/// What is used of winsqlite3.dll.
struct Api {
    open: unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int,
    close: unsafe extern "system" fn(*mut c_void) -> c_int,
    prepare: unsafe extern "system" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int,
    bind_int64: unsafe extern "system" fn(*mut c_void, c_int, i64) -> c_int,
    step: unsafe extern "system" fn(*mut c_void) -> c_int,
    column_count: unsafe extern "system" fn(*mut c_void) -> c_int,
    column_blob: unsafe extern "system" fn(*mut c_void, c_int) -> *const c_void,
    column_bytes: unsafe extern "system" fn(*mut c_void, c_int) -> c_int,
    finalize: unsafe extern "system" fn(*mut c_void) -> c_int,
}

impl Api {
    /// It stays loaded from then on.
    fn get() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(Api::load).as_ref()
    }

    fn load() -> Option<Api> {
        // SAFETY: the types are those of SQLite's own header (sqlite3.h).
        unsafe {
            let dll = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            Some(Api {
                open: transmute(GetProcAddress(dll, s!("sqlite3_open_v2"))?),
                close: transmute(GetProcAddress(dll, s!("sqlite3_close"))?),
                prepare: transmute(GetProcAddress(dll, s!("sqlite3_prepare_v2"))?),
                bind_int64: transmute(GetProcAddress(dll, s!("sqlite3_bind_int64"))?),
                step: transmute(GetProcAddress(dll, s!("sqlite3_step"))?),
                column_count: transmute(GetProcAddress(dll, s!("sqlite3_column_count"))?),
                column_blob: transmute(GetProcAddress(dll, s!("sqlite3_column_blob"))?),
                column_bytes: transmute(GetProcAddress(dll, s!("sqlite3_column_bytes"))?),
                finalize: transmute(GetProcAddress(dll, s!("sqlite3_finalize"))?),
            })
        }
    }

    /// The value in column `i` of the row `statement` stands on.
    unsafe fn text(&self, statement: *mut c_void, i: c_int) -> String {
        unsafe {
            // In this order: asking for the value may change how long it is.
            let start = (self.column_blob)(statement, i).cast::<u8>();
            let len = (self.column_bytes)(statement, i);
            if start.is_null() || len <= 0 {
                return String::new();
            }
            String::from_utf8_lossy(std::slice::from_raw_parts(start, len as usize)).into_owned()
        }
    }
}

/// One of them, open only as long as it is needed: a program may want to
/// replace its file.
pub struct Db {
    api: &'static Api,
    db: *mut c_void,
}

impl Db {
    pub fn open(path: &Path) -> Option<Db> {
        Db::open_as(path, READONLY)
    }

    /// A new one, to try things with.
    #[cfg(test)]
    pub fn made_up(path: &Path) -> Db {
        const READWRITE: c_int = 2;
        const CREATE: c_int = 4;
        Db::open_as(path, READWRITE | CREATE).expect("a database for a test")
    }

    fn open_as(path: &Path, flags: c_int) -> Option<Db> {
        let path = CString::new(path.to_str()?).ok()?;
        // It has to be closed even when opening it failed.
        let mut db = Db { api: Api::get()?, db: null_mut() };
        let ok = unsafe { (db.api.open)(path.as_ptr(), &mut db.db, flags, null()) } == 0;
        ok.then_some(db)
    }

    /// Every value as text, nothing as an empty one. `arg` stands for `?1`.
    /// `None` when the question makes no sense there, for example after an
    /// update of that program.
    pub fn rows(&self, sql: &CStr, arg: i64) -> Option<Vec<Vec<String>>> {
        let api = self.api;
        let mut statement = null_mut();
        let mut out = Vec::new();
        // SAFETY: the statement is only used until `finalize`, and the values
        // of a row are copied before the next step.
        unsafe {
            if (api.prepare)(self.db, sql.as_ptr(), -1, &mut statement, null_mut()) != 0 {
                return None;
            }
            // Refused when there is no `?1`, which is fine.
            (api.bind_int64)(statement, 1, arg);
            let end = loop {
                match (api.step)(statement) {
                    ROW => out.push((0..(api.column_count)(statement)).map(|i| api.text(statement, i)).collect()),
                    end => break end,
                }
            };
            (api.finalize)(statement);
            (end == DONE).then_some(out)
        }
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe {
            (self.api.close)(self.db);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_as_text() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        assert_eq!(db.rows(c"SELECT 'zażółć', ?1 + 1, NULL UNION ALL SELECT x'41', 2.5, ''", 41).unwrap(), [["zażółć", "42", ""], ["A", "2.5", ""]]);
        assert!(db.rows(c"SELECT x FROM nothing", 0).is_none());
        assert!(Db::open(Path::new(r"C:\no\such.db")).is_none());
    }

    #[test]
    fn a_database_is_only_ever_read() {
        let file = std::env::temp_dir().join(format!("np-sqlite-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&file);
        {
            let db = Db::made_up(&file);
            assert_eq!(db.rows(c"CREATE TABLE T (A)", 0), Some(vec![]));
            assert_eq!(db.rows(c"INSERT INTO T VALUES (?1)", 7), Some(vec![]));
        }
        let db = Db::open(&file).unwrap();
        assert_eq!(db.rows(c"SELECT A FROM T", 0).unwrap(), [["7"]]);
        assert!(db.rows(c"DELETE FROM T", 0).is_none(), "read only");
        assert_eq!(db.rows(c"SELECT A FROM T", 0).unwrap().len(), 1);
        drop(db);
        std::fs::remove_file(&file).unwrap();
    }
}
