use rusqlite::{params, Connection, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessRule {
    pub id: i64,
    pub process_name: String,
    pub category: String, // 'whitelist' | 'blacklist' | 'ambiguous'
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FocusSessionRecord {
    pub id: String,
    pub task_id: Option<i64>,
    pub task_title: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub target_duration_minutes: u32,
    pub actual_duration_seconds: u32,
    pub status: String, // 'running' | 'completed' | 'aborted'
    pub diversion_count: u32,
    pub synced_to_backend: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiversionEventRecord {
    pub id: String,
    pub session_id: String,
    pub timestamp: String,
    pub trigger_type: String,
    pub detected_title: Option<String>,
    pub bypassed: bool,
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
}

impl Database {
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    pub fn new_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        db.init_schema()?;
        Ok(db)
    }

    fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn init_schema(&self) -> Result<()> {
        let conn = self.lock_conn();

        conn.execute_batch(
            r#"
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS schema_metadata (
                key TEXT PRIMARY KEY,
                value TEXT
            );

            CREATE TABLE IF NOT EXISTS local_rules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                process_name TEXT NOT NULL UNIQUE,
                category TEXT NOT NULL CHECK(category IN ('whitelist', 'blacklist', 'ambiguous')),
                created_at DATETIME DEFAULT CURRENT_TIMESTAMP
            );

            CREATE TABLE IF NOT EXISTS focus_sessions (
                id TEXT PRIMARY KEY,
                task_id INTEGER,
                task_title TEXT NOT NULL,
                started_at DATETIME NOT NULL,
                ended_at DATETIME,
                target_duration_minutes INTEGER NOT NULL,
                actual_duration_seconds INTEGER DEFAULT 0,
                status TEXT NOT NULL CHECK(status IN ('running', 'completed', 'aborted')),
                diversion_count INTEGER DEFAULT 0,
                synced_to_backend BOOLEAN DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS diversion_events (
                id TEXT PRIMARY KEY,
                session_id TEXT NOT NULL REFERENCES focus_sessions(id),
                timestamp DATETIME DEFAULT CURRENT_TIMESTAMP,
                trigger_type TEXT NOT NULL,
                detected_title TEXT,
                bypassed BOOLEAN NOT NULL DEFAULT 0
            );
            "#,
        )?;

        // Only seed default rules once so user deletions are preserved
        let already_seeded: bool = conn
            .query_row(
                "SELECT 1 FROM schema_metadata WHERE key = 'seeds_initialized'",
                [],
                |_| Ok(true),
            )
            .unwrap_or(false);

        if !already_seeded {
            conn.execute_batch(
                r#"
                INSERT OR IGNORE INTO local_rules (process_name, category) VALUES
                    ('code.exe', 'whitelist'),
                    ('cursor.exe', 'whitelist'),
                    ('windowsterminal.exe', 'whitelist'),
                    ('powershell.exe', 'whitelist'),
                    ('cmd.exe', 'whitelist'),
                    ('steam.exe', 'blacklist'),
                    ('discord.exe', 'blacklist'),
                    ('spotify.exe', 'blacklist'),
                    ('telegram.exe', 'blacklist');

                INSERT OR REPLACE INTO schema_metadata (key, value) VALUES ('seeds_initialized', '1');
                "#,
            )?;
        }

        Ok(())
    }

    pub fn get_rules(&self) -> Result<Vec<ProcessRule>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare("SELECT id, process_name, category, created_at FROM local_rules ORDER BY process_name ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok(ProcessRule {
                id: row.get(0)?,
                process_name: row.get(1)?,
                category: row.get(2)?,
                created_at: row.get(3)?,
            })
        })?;

        let mut rules = Vec::new();
        for r in rows {
            rules.push(r?);
        }
        Ok(rules)
    }

    pub fn add_rule(&self, process_name: &str, category: &str) -> Result<()> {
        let conn = self.lock_conn();
        let name = process_name.trim().to_lowercase();
        conn.execute(
            "INSERT INTO local_rules (process_name, category) VALUES (?1, ?2)
             ON CONFLICT(process_name) DO UPDATE SET category = excluded.category",
            params![name, category],
        )?;
        Ok(())
    }

    pub fn delete_rule(&self, id: i64) -> Result<()> {
        let conn = self.lock_conn();
        let affected = conn.execute("DELETE FROM local_rules WHERE id = ?1", params![id])?;
        if affected == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn insert_session(&self, record: &FocusSessionRecord) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            r#"INSERT INTO focus_sessions 
               (id, task_id, task_title, started_at, ended_at, target_duration_minutes, actual_duration_seconds, status, diversion_count, synced_to_backend)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)"#,
            params![
                record.id,
                record.task_id,
                record.task_title,
                record.started_at,
                record.ended_at,
                record.target_duration_minutes,
                record.actual_duration_seconds,
                record.status,
                record.diversion_count,
                record.synced_to_backend
            ],
        )?;
        Ok(())
    }

    pub fn update_session_end(
        &self,
        id: &str,
        ended_at: &str,
        actual_duration_seconds: u32,
        status: &str,
        diversion_count: u32,
    ) -> Result<()> {
        let conn = self.lock_conn();
        let affected = conn.execute(
            r#"UPDATE focus_sessions 
               SET ended_at = ?2, actual_duration_seconds = ?3, status = ?4, diversion_count = ?5
               WHERE id = ?1"#,
            params![id, ended_at, actual_duration_seconds, status, diversion_count],
        )?;
        if affected == 0 {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
        Ok(())
    }

    pub fn abort_orphaned_running_sessions(&self, ended_at: &str) -> Result<usize> {
        let conn = self.lock_conn();
        conn.execute(
            r#"UPDATE focus_sessions
               SET status = 'aborted',
                   ended_at = COALESCE(ended_at, ?1),
                   actual_duration_seconds = CASE
                       WHEN actual_duration_seconds > 0 THEN actual_duration_seconds
                       ELSE COALESCE(
                           CAST(ROUND(MAX(0, (julianday(COALESCE(ended_at, ?1)) - julianday(started_at)) * 86400)) AS INTEGER),
                           0
                       )
                   END
               WHERE status = 'running'"#,
            params![ended_at],
        )
    }

    pub fn get_recent_sessions(&self, limit: u32) -> Result<Vec<FocusSessionRecord>> {
        let conn = self.lock_conn();
        let mut stmt = conn.prepare(
            r#"SELECT id, task_id, task_title, started_at, ended_at, target_duration_minutes, actual_duration_seconds, status, diversion_count, synced_to_backend
               FROM focus_sessions ORDER BY started_at DESC LIMIT ?1"#
        )?;
        let rows = stmt.query_map(params![limit], |row| {
            Ok(FocusSessionRecord {
                id: row.get(0)?,
                task_id: row.get(1)?,
                task_title: row.get(2)?,
                started_at: row.get(3)?,
                ended_at: row.get(4)?,
                target_duration_minutes: row.get(5)?,
                actual_duration_seconds: row.get(6)?,
                status: row.get(7)?,
                diversion_count: row.get(8)?,
                synced_to_backend: row.get(9)?,
            })
        })?;

        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn record_diversion(&self, record: &DiversionEventRecord) -> Result<()> {
        let conn = self.lock_conn();
        conn.execute(
            r#"INSERT INTO diversion_events (id, session_id, timestamp, trigger_type, detected_title, bypassed)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6)"#,
            params![
                record.id,
                record.session_id,
                record.timestamp,
                record.trigger_type,
                record.detected_title,
                record.bypassed
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_schema_init_and_rules() {
        let db = Database::new_in_memory().unwrap();
        let rules = db.get_rules().unwrap();
        assert!(!rules.is_empty(), "Expected seed rules");

        db.add_rule("testapp.exe", "blacklist").unwrap();
        let updated = db.get_rules().unwrap();
        assert!(updated.iter().any(|r| r.process_name == "testapp.exe"));

        let rule = updated.iter().find(|r| r.process_name == "testapp.exe").unwrap();
        db.delete_rule(rule.id).unwrap();

        // Deleting non-existent rule should return error
        assert!(db.delete_rule(99999).is_err());
    }

    #[test]
    fn test_update_session_end_affected_rows() {
        let db = Database::new_in_memory().unwrap();
        assert!(db.update_session_end("missing_id", "2026-01-01T00:00:00Z", 100, "completed", 0).is_err());
    }

    #[test]
    fn test_seed_once_rule_deletion_persistence() {
        let temp_dir = std::env::temp_dir().join(format!("task_buddy_test_{}", chrono::Utc::now().timestamp_millis()));
        let _ = std::fs::create_dir_all(&temp_dir);
        let db_file = temp_dir.join("test_reopen.db");

        // First open: seeds default rules
        let db1 = Database::new(&db_file).unwrap();
        let rules1 = db1.get_rules().unwrap();
        assert!(!rules1.is_empty(), "Should have seeded rules");

        // Delete one seeded rule (e.g. steam.exe)
        let steam_rule = rules1.iter().find(|r| r.process_name == "steam.exe").unwrap();
        let steam_id = steam_rule.id;
        db1.delete_rule(steam_id).unwrap();
        drop(db1);

        // Second open: re-opens database, should NOT re-seed steam.exe
        let db2 = Database::new(&db_file).unwrap();
        let rules2 = db2.get_rules().unwrap();
        assert!(
            !rules2.iter().any(|r| r.process_name == "steam.exe"),
            "Deleted seeded rule must remain deleted after database reopening"
        );

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn test_abort_orphaned_running_sessions() {
        let db = Database::new_in_memory().unwrap();
        let rec = FocusSessionRecord {
            id: "sess_orphan".to_string(),
            task_id: None,
            task_title: "Crashed session".to_string(),
            started_at: "2026-12-10T00:00:00Z".to_string(),
            ended_at: None,
            target_duration_minutes: 25,
            actual_duration_seconds: 0,
            status: "running".to_string(),
            diversion_count: 0,
            synced_to_backend: false,
        };
        db.insert_session(&rec).unwrap();
        let affected = db.abort_orphaned_running_sessions("2026-12-10T01:00:00Z").unwrap();
        assert_eq!(affected, 1);
        let rows = db.get_recent_sessions(5).unwrap();
        assert_eq!(rows[0].status, "aborted");
        assert!(rows[0].ended_at.is_some());
        assert_eq!(rows[0].actual_duration_seconds, 3600);
    }
}
