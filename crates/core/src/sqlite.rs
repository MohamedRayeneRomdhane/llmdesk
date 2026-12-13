//! Read-only queries through the SQLite that ships with Windows.

use std::path::Path;

/// The few functions needed, as documented at <https://www.sqlite.org/c3ref/intro.html>.
#[cfg(windows)]
mod ffi {
    use std::ffi::{c_char, c_int, c_void};

    pub const OK: c_int = 0;
    pub const ROW: c_int = 100;
    pub const DONE: c_int = 101;
    pub const OPEN_READONLY: c_int = 1;
    #[cfg(test)]
    pub const OPEN_READWRITE_CREATE: c_int = 2 | 4;

    #[link(name = "winsqlite3", kind = "raw-dylib")]
    unsafe extern "system" {
        pub fn sqlite3_open_v2(file: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
        pub fn sqlite3_close_v2(db: *mut c_void) -> c_int;
        pub fn sqlite3_busy_timeout(db: *mut c_void, millis: c_int) -> c_int;
        pub fn sqlite3_prepare_v2(
            db: *mut c_void,
            sql: *const c_char,
            len: c_int,
            statement: *mut *mut c_void,
            tail: *mut *const c_char,
        ) -> c_int;
        pub fn sqlite3_step(statement: *mut c_void) -> c_int;
        pub fn sqlite3_finalize(statement: *mut c_void) -> c_int;
        pub fn sqlite3_column_count(statement: *mut c_void) -> c_int;
        pub fn sqlite3_column_text(statement: *mut c_void, index: c_int) -> *const c_char;
    }
}

/// All rows with every column as text, or `None` if the file cannot be read right now.
#[cfg(windows)]
pub fn query(file: &Path, sql: &str) -> Option<Vec<Vec<String>>> {
    query_with(file, sql, ffi::OPEN_READONLY)
}

#[cfg(windows)]
fn query_with(file: &Path, sql: &str, flags: i32) -> Option<Vec<Vec<String>>> {
    use std::ffi::{CStr, CString, c_void};
    use std::ptr::{null, null_mut};

    use ffi::*;

    struct Db(*mut c_void);
    impl Drop for Db {
        fn drop(&mut self) {
            // SAFETY: closing a handle from `sqlite3_open_v2`, which may be null.
            unsafe { sqlite3_close_v2(self.0) };
        }
    }
    struct Statement(*mut c_void);
    impl Drop for Statement {
        fn drop(&mut self) {
            // SAFETY: finalising a statement from `sqlite3_prepare_v2`, which may be null.
            unsafe { sqlite3_finalize(self.0) };
        }
    }

    let file = CString::new(file.to_str()?).ok()?;
    let sql = CString::new(sql).ok()?;
    // SAFETY: all strings are null-terminated and outlive the calls. Handles are used only after
    // their creation succeeded, and the statement is dropped before the database.
    unsafe {
        let mut db = Db(null_mut());
        let opened = sqlite3_open_v2(file.as_ptr(), &mut db.0, flags, null());
        if opened != OK {
            return None;
        }
        // Its owner may be writing at this moment.
        sqlite3_busy_timeout(db.0, 100);
        let mut statement = Statement(null_mut());
        let prepared = sqlite3_prepare_v2(db.0, sql.as_ptr(), -1, &mut statement.0, null_mut());
        if prepared != OK {
            return None;
        }
        let mut rows = Vec::new();
        loop {
            match sqlite3_step(statement.0) {
                ROW => {}
                DONE => return Some(rows),
                _ => return None,
            }
            let column = |index| {
                let text = sqlite3_column_text(statement.0, index);
                let text = (!text.is_null()).then(|| CStr::from_ptr(text).to_string_lossy().into_owned());
                text.unwrap_or_default()
            };
            rows.push((0..sqlite3_column_count(statement.0)).map(column).collect());
        }
    }
}

#[cfg(not(windows))]
pub fn query(_file: &Path, _sql: &str) -> Option<Vec<Vec<String>>> {
    None
}

/// Creates and changes test databases.
#[cfg(all(test, windows))]
pub fn execute(file: &Path, sql: &str) {
    query_with(file, sql, ffi::OPEN_READWRITE_CREATE).expect(sql);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn reads_rows_and_never_writes() {
        let dir = TempDir::new("sqlite");
        let file = dir.path().join("a.db");
        assert_eq!(query(&file, "SELECT 1"), None);
        assert!(!file.exists());
        execute(&file, "CREATE TABLE t (a text, b integer)");
        execute(&file, "INSERT INTO t VALUES ('é', 1), (NULL, 2)");
        let rows = query(&file, "SELECT a, b FROM t ORDER BY b").unwrap();
        assert_eq!(rows, [["é", "1"], ["", "2"]]);
        assert_eq!(query(&file, "DELETE FROM t"), None);
        assert_eq!(query(&file, "SELECT * FROM missing"), None);
    }
}
