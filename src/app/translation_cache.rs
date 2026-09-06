use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};

use crate::translation::CacheKey;

const CACHE_TTL_SECS: i64 = 30 * 24 * 60 * 60;
const CACHE_MAX_ROWS: i64 = 10_000;
const PUTS_PER_PRUNE: u64 = 100;
const VACUUM_BUSY_TIMEOUT: Duration = Duration::from_secs(30);
const UI_BUSY_TIMEOUT: Duration = Duration::from_millis(100);

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("캐시 데이터베이스를 열 수 없습니다: {0}")]
    Open(rusqlite::Error),
    #[error("캐시 쿼리 실패: {0}")]
    Query(rusqlite::Error),
}

pub struct TranslationCacheStore {
    conn: Option<RefCell<Connection>>,
    db_path: Option<PathBuf>,
    puts_since_prune: Cell<u64>,
    clear_in_progress: Arc<AtomicBool>,
    #[cfg(not(test))]
    prune_in_progress: Arc<AtomicBool>,
}

impl TranslationCacheStore {
    pub fn open(path: &Path) -> Self {
        match Self::open_inner(path) {
            Ok(conn) => {
                let store = Self {
                    conn: Some(RefCell::new(conn)),
                    db_path: Some(path.to_path_buf()),
                    puts_since_prune: Cell::new(0),
                    clear_in_progress: Arc::new(AtomicBool::new(false)),
                    #[cfg(not(test))]
                    prune_in_progress: Arc::new(AtomicBool::new(false)),
                };
                store.schedule_prune();
                store
            }
            Err(error) => {
                tracing::warn!("번역 캐시를 열 수 없어 캐싱 없이 진행합니다: {error}");
                Self {
                    conn: None,
                    db_path: None,
                    puts_since_prune: Cell::new(0),
                    clear_in_progress: Arc::new(AtomicBool::new(false)),
                    #[cfg(not(test))]
                    prune_in_progress: Arc::new(AtomicBool::new(false)),
                }
            }
        }
    }

    fn now_secs() -> i64 {
        time::OffsetDateTime::now_utc().unix_timestamp()
    }

    #[cfg(test)]
    fn prune(&self) {
        self.prune_at(Self::now_secs());
    }

    #[cfg(test)]
    fn prune_at(&self, now: i64) {
        let Some(conn) = self.conn.as_ref() else {
            return;
        };
        let conn = conn.borrow();
        let cutoff = now - CACHE_TTL_SECS;
        match conn.execute(
            "DELETE FROM translation_cache WHERE updated_at < ?1",
            [cutoff],
        ) {
            Ok(removed) if removed > 0 => {
                tracing::debug!(removed, "translation cache TTL prune");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("번역 캐시 TTL 정리 실패: {error}");
                return;
            }
        }
        match conn.execute(
            "DELETE FROM translation_cache
             WHERE rowid NOT IN (
                 SELECT rowid
                 FROM translation_cache
                 ORDER BY updated_at DESC
                 LIMIT ?1
             )",
            [CACHE_MAX_ROWS],
        ) {
            Ok(removed) if removed > 0 => {
                tracing::debug!(removed, "translation cache cap prune");
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("번역 캐시 상한 정리 실패: {error}");
            }
        }
    }

    fn open_inner(path: &Path) -> Result<Connection, CacheError> {
        let conn = Connection::open(path).map_err(CacheError::Open)?;
        conn.busy_timeout(UI_BUSY_TIMEOUT)
            .map_err(CacheError::Query)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(CacheError::Query)?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(CacheError::Query)?;
        conn.execute(
            "CREATE TABLE IF NOT EXISTS translation_cache (
                engine_id TEXT NOT NULL,
                source_lang TEXT NOT NULL,
                target_lang TEXT NOT NULL,
                original TEXT NOT NULL,
                translation TEXT NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (engine_id, source_lang, target_lang, original)
            )",
            [],
        )
        .map_err(CacheError::Query)?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_translation_cache_updated_at
             ON translation_cache(updated_at)",
            [],
        )
        .map_err(CacheError::Query)?;
        crate::translation::mys_usage::initialize_schema(&conn).map_err(CacheError::Query)?;
        Ok(conn)
    }

    pub fn get(&self, key: &CacheKey) -> Option<String> {
        if self.clear_in_progress.load(Ordering::Acquire) {
            return None;
        }
        let conn = self.conn.as_ref()?;
        let conn = conn.borrow();
        let result = conn
            .prepare_cached(
                "SELECT translation FROM translation_cache
                 WHERE engine_id = ?1 AND source_lang = ?2 AND target_lang = ?3 AND original = ?4",
            )
            .and_then(|mut stmt| {
                stmt.query_row(
                    params![
                        key.engine_id,
                        key.source_lang,
                        key.target_lang,
                        key.original
                    ],
                    |row| row.get::<_, String>(0),
                )
            })
            .optional();
        match result {
            Ok(value) => value,
            Err(error) => {
                tracing::warn!("번역 캐시 조회 실패: {error}");
                None
            }
        }
    }

    pub fn put(&self, key: &CacheKey, translation: &str) {
        if self.clear_in_progress.load(Ordering::Acquire) {
            return;
        }
        #[cfg(not(test))]
        if self.prune_in_progress.load(Ordering::Acquire) {
            return;
        }
        let Some(conn) = self.conn.as_ref() else {
            return;
        };
        let now = Self::now_secs();
        let result = {
            let conn = conn.borrow();
            conn.prepare_cached(
                "INSERT INTO translation_cache (engine_id, source_lang, target_lang, original, translation, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(engine_id, source_lang, target_lang, original)
                 DO UPDATE SET translation = excluded.translation, updated_at = excluded.updated_at",
            ).and_then(|mut stmt| {
                stmt.execute(params![
                    key.engine_id,
                    key.source_lang,
                    key.target_lang,
                    key.original,
                    translation,
                    now
                ])
            })
        };
        if let Err(error) = result {
            tracing::warn!("번역 캐시 저장 실패: {error}");
            return;
        }
        let puts = self.puts_since_prune.get() + 1;
        if puts >= PUTS_PER_PRUNE {
            self.puts_since_prune.set(0);
            self.schedule_prune();
        } else {
            self.puts_since_prune.set(puts);
        }
    }

    pub fn clear(&self) {
        self.puts_since_prune.set(0);
        let Some(path) = self.db_path.as_ref() else {
            return;
        };
        if self
            .clear_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let path = path.to_path_buf();
        let in_progress = Arc::clone(&self.clear_in_progress);
        let spawn = std::thread::Builder::new()
            .name("anemone-cache-clear".to_string())
            .spawn(move || {
                let result = Connection::open(&path).and_then(|conn| {
                    conn.busy_timeout(VACUUM_BUSY_TIMEOUT)?;
                    conn.execute("DELETE FROM translation_cache", [])?;
                    conn.execute("VACUUM", [])?;
                    Ok(())
                });
                in_progress.store(false, Ordering::Release);
                match result {
                    Ok(()) => tracing::debug!("translation cache clear complete"),
                    Err(error) => tracing::warn!("번역 캐시 비우기 실패: {error}"),
                }
            });
        if let Err(error) = spawn {
            self.clear_in_progress.store(false, Ordering::Release);
            tracing::warn!("번역 캐시 정리 스레드를 시작하지 못했습니다: {error}");
        }
    }

    #[cfg(not(test))]
    fn prune_in_background(&self) {
        let Some(path) = self.db_path.as_ref() else {
            return;
        };
        if self
            .prune_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let path = path.to_path_buf();
        let in_progress = Arc::clone(&self.prune_in_progress);
        let now = Self::now_secs();
        let spawn = std::thread::Builder::new()
            .name("anemone-cache-prune".to_string())
            .spawn(move || {
                let result = Connection::open(&path).and_then(|conn| {
                    conn.busy_timeout(VACUUM_BUSY_TIMEOUT)?;
                    Self::prune_connection(&conn, now);
                    Ok(())
                });
                in_progress.store(false, Ordering::Release);
                if let Err(error) = result {
                    tracing::warn!("번역 캐시 백그라운드 정리 실패: {error}");
                }
            });
        if let Err(error) = spawn {
            self.prune_in_progress.store(false, Ordering::Release);
            tracing::warn!("번역 캐시 정리 스레드를 시작하지 못했습니다: {error}");
        }
    }

    fn schedule_prune(&self) {
        #[cfg(test)]
        self.prune();
        #[cfg(not(test))]
        self.prune_in_background();
    }

    #[cfg(not(test))]
    fn prune_connection(conn: &Connection, now: i64) {
        let cutoff = now - CACHE_TTL_SECS;
        match conn.execute(
            "DELETE FROM translation_cache WHERE updated_at < ?1",
            [cutoff],
        ) {
            Ok(removed) if removed > 0 => tracing::debug!(removed, "translation cache TTL prune"),
            Ok(_) => {}
            Err(error) => {
                tracing::warn!("번역 캐시 TTL 정리 실패: {error}");
                return;
            }
        }
        match conn.execute(
            "DELETE FROM translation_cache
             WHERE rowid NOT IN (
                 SELECT rowid FROM translation_cache
                 ORDER BY updated_at DESC LIMIT ?1
             )",
            [CACHE_MAX_ROWS],
        ) {
            Ok(removed) if removed > 0 => tracing::debug!(removed, "translation cache cap prune"),
            Ok(_) => {}
            Err(error) => tracing::warn!("번역 캐시 상한 정리 실패: {error}"),
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cache.rs"]
mod tests;
