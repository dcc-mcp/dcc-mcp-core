//! Bounded read-only SQLite connection pool for gateway admin queries.
//!
//! Reuses prepared statements across concurrent admin reads and sets a 5-second
//! `busy_timeout` so WAL checkpoints or writer batches do not surface spurious
//! `SQLITE_BUSY` failures.

use std::ops::Deref;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

const MAX_IDLE_RO_CONNS: usize = 4;
const RO_BUSY_TIMEOUT_MS: u64 = 5_000;

/// Small bounded pool of read-only SQLite connections.
pub(super) struct SqliteReadPool {
    path: PathBuf,
    idle: Mutex<Vec<Connection>>,
    max_idle: usize,
}

impl SqliteReadPool {
    pub(super) fn new(path: PathBuf) -> Self {
        Self {
            path,
            idle: Mutex::new(Vec::with_capacity(MAX_IDLE_RO_CONNS)),
            max_idle: MAX_IDLE_RO_CONNS,
        }
    }

    pub(super) fn path(&self) -> &PathBuf {
        &self.path
    }

    pub(super) fn checkout(&self) -> Option<PooledConnection<'_>> {
        if let Ok(mut guard) = self.idle.lock()
            && let Some(conn) = guard.pop()
        {
            return Some(PooledConnection {
                pool: self,
                conn: Some(conn),
            });
        }
        let conn = Connection::open_with_flags(
            &self.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .ok()?;
        let _ = conn.busy_timeout(Duration::from_millis(RO_BUSY_TIMEOUT_MS));
        let _ = conn.execute_batch("PRAGMA query_only = ON; PRAGMA temp_store = MEMORY;");
        Some(PooledConnection {
            pool: self,
            conn: Some(conn),
        })
    }

    fn return_conn(&self, conn: Connection) {
        if let Ok(mut guard) = self.idle.lock()
            && guard.len() < self.max_idle
        {
            guard.push(conn);
        }
    }
}

/// Checked-out read-only SQLite connection returned to [`SqliteReadPool`] on drop.
pub(super) struct PooledConnection<'a> {
    pool: &'a SqliteReadPool,
    conn: Option<Connection>,
}

impl Deref for PooledConnection<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.conn.as_ref().expect("pooled connection taken")
    }
}

impl Drop for PooledConnection<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            self.pool.return_conn(conn);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn pool_reuses_connections_up_to_cap() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("pool.sqlite");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE t (id INTEGER PRIMARY KEY);")
                .unwrap();
        }
        let pool = SqliteReadPool::new(db);
        {
            let c1 = pool.checkout().unwrap();
            let c2 = pool.checkout().unwrap();
            let count1: i64 = c1
                .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
                .unwrap();
            let count2: i64 = c2
                .query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count1, 0);
            assert_eq!(count2, 0);
        }
        assert_eq!(pool.idle.lock().unwrap().len(), 2);
    }
}
