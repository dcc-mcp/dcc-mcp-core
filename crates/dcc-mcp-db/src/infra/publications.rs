//! Transactional catalog and content-addressed bodies for Gateway review pages.

use std::path::Path;

use dcc_mcp_artefact::publication::{
    Publication, PublicationFile, PublicationFiles, PublicationSummary,
};
use rusqlite::{Connection, OptionalExtension, Row, TransactionBehavior, params};

const SCHEMA: &str = "
    BEGIN IMMEDIATE;
    CREATE TABLE IF NOT EXISTS bodies (digest TEXT PRIMARY KEY, bytes BLOB NOT NULL);
    CREATE TABLE IF NOT EXISTS revisions (
        seq INTEGER PRIMARY KEY, id TEXT NOT NULL, version INTEGER NOT NULL,
        title TEXT NOT NULL, job_id TEXT, files TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
        UNIQUE(id,version)
    );
    CREATE TABLE IF NOT EXISTS publications (
        id TEXT PRIMARY KEY, project_id TEXT, head INTEGER NOT NULL UNIQUE REFERENCES revisions(seq)
    );
    CREATE INDEX IF NOT EXISTS publications_project ON publications(project_id,head);
    CREATE INDEX IF NOT EXISTS revisions_history ON revisions(id,seq);
    CREATE TABLE IF NOT EXISTS revision_jobs (
        job_id TEXT NOT NULL, seq INTEGER NOT NULL REFERENCES revisions(seq), PRIMARY KEY(job_id,seq)
    ) WITHOUT ROWID;
    PRAGMA user_version = 1;
    COMMIT;
";

const SUMMARY_COLUMNS: &str = "r.id, r.version, r.title, p.project_id, r.job_id, r.created_at";

#[derive(Debug, thiserror::Error)]
pub enum PublicationError {
    #[error("Publication, version or file not found")]
    NotFound,
    #[error("Version conflict: expected {expected}, current version is {actual}")]
    Conflict { expected: i64, actual: i64 },
    #[error("Unsupported publication catalog version {0}")]
    UnsupportedSchema(i64),
    #[error(transparent)]
    Database(#[from] rusqlite::Error),
    #[error(transparent)]
    Manifest(#[from] serde_json::Error),
}

type Result<T> = std::result::Result<T, PublicationError>;

pub struct PublicationStore(Connection);

pub struct NewRevision {
    pub id: String,
    pub expected_version: i64,
    pub title: String,
    pub project_id: Option<String>,
    /// The publishing job, or the producer job when there is exactly one.
    pub job_id: Option<String>,
    /// Jobs that produced the newly imported files, plus the publishing job.
    pub jobs: std::collections::BTreeSet<String>,
    pub files: PublicationFiles,
    pub bodies: Vec<(String, Vec<u8>)>,
}

#[derive(Debug, Default)]
pub struct PublicationQuery {
    pub id: Option<String>,
    pub project_id: Option<String>,
    pub job_id: Option<String>,
    pub before: Option<i64>,
    pub limit: usize,
}

pub struct PublicationPage {
    pub publications: Vec<PublicationSummary>,
    pub next_cursor: Option<i64>,
}

impl PublicationStore {
    pub fn open(path: &Path) -> Result<Self> {
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(10))?;
        db.pragma_update(None, "foreign_keys", true)?;
        match db.pragma_query_value(None, "user_version", |row| row.get(0))? {
            0 => db.execute_batch(SCHEMA)?,
            1 => (),
            version => return Err(PublicationError::UnsupportedSchema(version)),
        }
        Ok(Self(db))
    }

    /// Compare and advance the head in the same transaction as the manifest, jobs and bodies.
    pub fn append(&mut self, revision: NewRevision) -> Result<Publication> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let actual: i64 = tx.query_row(
            "SELECT r.version FROM publications p JOIN revisions r ON r.seq=p.head WHERE p.id=?",
            [&revision.id], |row| row.get(0),
        ).optional()?.unwrap_or(0);
        if actual != revision.expected_version {
            return Err(PublicationError::Conflict {
                expected: revision.expected_version,
                actual,
            });
        }
        {
            let mut insert =
                tx.prepare("INSERT INTO bodies VALUES (?,?) ON CONFLICT(digest) DO NOTHING")?;
            for (digest, bytes) in revision.bodies {
                insert.execute(params![digest, bytes])?;
            }
        }
        let version = actual + 1;
        let (seq, created_at) = tx.query_row(
            "INSERT INTO revisions(id,version,title,job_id,files) VALUES (?,?,?,?,?) RETURNING seq,created_at",
            params![revision.id, version, revision.title, revision.job_id, serde_json::to_string(&revision.files)?],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)),
        )?;
        let project_id = tx.query_row(
            "INSERT INTO publications(id,project_id,head) VALUES (?,?,?)
             ON CONFLICT(id) DO UPDATE SET head=excluded.head RETURNING project_id",
            params![revision.id, revision.project_id, seq],
            |row| row.get(0),
        )?;
        {
            let mut insert = tx.prepare("INSERT INTO revision_jobs VALUES (?,?)")?;
            for job in revision.jobs {
                insert.execute(params![job, seq])?;
            }
        }
        tx.commit()?;
        Ok(Publication {
            summary: PublicationSummary {
                id: revision.id,
                version,
                title: revision.title,
                project_id,
                job_id: revision.job_id,
                created_at,
            },
            files: revision.files,
        })
    }

    pub fn read(&self, id: &str, version: Option<i64>) -> Result<Publication> {
        let sql = format!(
            "SELECT {SUMMARY_COLUMNS},r.files FROM publications p JOIN revisions r ON r.seq =
                CASE WHEN ?2 IS NULL THEN p.head
                     ELSE (SELECT seq FROM revisions WHERE id=p.id AND version=?2) END
             WHERE p.id=?1"
        );
        let (summary, files) = self
            .0
            .query_row(&sql, params![id, version], |row| {
                Ok((summary(row)?, row.get::<_, String>(6)?))
            })
            .optional()?
            .ok_or(PublicationError::NotFound)?;
        Ok(Publication {
            summary,
            files: serde_json::from_str(&files)?,
        })
    }

    pub fn file(&self, id: &str, version: i64, name: &str) -> Result<(PublicationFile, Vec<u8>)> {
        let mut publication = self.read(id, Some(version))?;
        let file = publication
            .files
            .remove(name)
            .ok_or(PublicationError::NotFound)?;
        let bytes = self.0.query_row(
            "SELECT bytes FROM bodies WHERE digest=?",
            [&file.digest],
            |r| r.get(0),
        )?;
        Ok((file, bytes))
    }

    /// Project queries return heads. A job or publication ID selects matching historical revisions.
    pub fn list(&self, query: PublicationQuery) -> Result<PublicationPage> {
        let historical = query.job_id.is_some() || query.id.is_some();
        let join = if historical {
            "r.id=p.id"
        } else {
            "r.seq=p.head"
        };
        let mut sql = format!(
            "SELECT {SUMMARY_COLUMNS},r.seq FROM publications p JOIN revisions r ON {join}"
        );
        if query.job_id.is_some() {
            sql.push_str(" JOIN revision_jobs j ON j.seq=r.seq");
        }
        sql.push_str(" WHERE r.seq < ?");
        let mut args: Vec<rusqlite::types::Value> = vec![query.before.unwrap_or(i64::MAX).into()];
        for (column, filter) in [
            ("p.id", query.id),
            ("p.project_id", query.project_id),
            ("j.job_id", query.job_id),
        ] {
            if let Some(value) = filter {
                sql.push_str(&format!(" AND {column}=?"));
                args.push(value.into());
            }
        }
        // The head index (including project_id, when filtered) supports recent-first pagination.
        sql.push_str(if historical {
            " ORDER BY r.seq DESC LIMIT ?"
        } else {
            " ORDER BY p.head DESC LIMIT ?"
        });
        let limit = query.limit.clamp(1, 100);
        args.push(((limit + 1) as i64).into());
        let mut stmt = self.0.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(args))?;
        let mut publications = Vec::new();
        let mut last_seq = None;
        while let Some(row) = rows.next()? {
            if publications.len() == limit {
                return Ok(PublicationPage {
                    publications,
                    next_cursor: last_seq,
                });
            }
            publications.push(summary(row)?);
            last_seq = Some(row.get(6)?);
        }
        Ok(PublicationPage {
            publications,
            next_cursor: None,
        })
    }
}

fn summary(row: &Row<'_>) -> rusqlite::Result<PublicationSummary> {
    Ok(PublicationSummary {
        id: row.get(0)?,
        version: row.get(1)?,
        title: row.get(2)?,
        project_id: row.get(3)?,
        job_id: row.get(4)?,
        created_at: row.get(5)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcc_mcp_artefact::{hash_bytes_sha256, publication::PAGE_NAME};

    fn revision(expected: i64, body: &[u8], job: &str) -> NewRevision {
        let digest = format!("sha256:{}", hash_bytes_sha256(body));
        let file = PublicationFile {
            digest: digest.clone(),
            size_bytes: body.len(),
            mime: "text/html".into(),
            source_uri: None,
            instance_id: None,
            producer_job_id: None,
            tool_call_id: None,
        };
        NewRevision {
            id: "0123456789abcdef0123456789abcdef".into(),
            expected_version: expected,
            title: "Lighting review".into(),
            project_id: Some("show-A".into()),
            job_id: Some(job.into()),
            jobs: [job.into()].into(),
            files: [(PAGE_NAME.to_owned(), file)].into(),
            bodies: vec![(digest, body.to_vec())],
        }
    }

    #[test]
    fn failed_job_index_write_rolls_back_revision_head_and_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("publications.sqlite3");
        let mut store = PublicationStore::open(&path).unwrap();
        let first = store.append(revision(0, b"first", "render-01")).unwrap();
        store
            .0
            .execute_batch(
                "CREATE TRIGGER reject_index BEFORE INSERT ON revision_jobs
            BEGIN SELECT RAISE(ABORT, 'simulated job index failure'); END;",
            )
            .unwrap();
        assert!(matches!(
            store.append(revision(1, b"second", "render-02")),
            Err(PublicationError::Database(_))
        ));
        drop(store);
        let db = PublicationStore::open(&path).unwrap();
        assert_eq!(db.read(&first.summary.id, None).unwrap().summary.version, 1);
        assert!(matches!(
            db.read(&first.summary.id, Some(2)),
            Err(PublicationError::NotFound)
        ));
        assert_eq!(
            db.file(&first.summary.id, 1, PAGE_NAME).unwrap().1,
            b"first"
        );
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM bodies", [], |row| row
                .get::<_, u32>(0))
                .unwrap(),
            1
        );
    }
}
