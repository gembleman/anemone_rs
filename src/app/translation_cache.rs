use std::cell::Cell;
#[cfg(test)]
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

#[cfg(test)]
use rusqlite::OptionalExtension;
use rusqlite::{Connection, params};

use crate::translation::CacheKey;

const CACHE_TTL_SECS: i64 = 30 * 24 * 60 * 60;
const CACHE_MAX_ROWS: i64 = 10_000;
const PUTS_PER_PRUNE: u64 = 100;
const VACUUM_BUSY_TIMEOUT: Duration = Duration::from_secs(30);
const UI_BUSY_TIMEOUT: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct MemoryKey {
    engine_id: String,
    source_lang: String,
    target_lang: String,
    original: String,
}

impl From<&CacheKey> for MemoryKey {
    fn from(key: &CacheKey) -> Self {
        Self {
            engine_id: key.engine_id.clone(),
            source_lang: key.source_lang.to_string(),
            target_lang: key.target_lang.to_string(),
            original: key.original.clone(),
        }
    }
}

enum CacheWrite {
    Put {
        key: CacheKey,
        translation: String,
        updated_at: i64,
        ack: Option<Sender<()>>,
    },
    Clear {
        ack: Option<Sender<()>>,
    },
    Prune {
        now: i64,
        ack: Option<Sender<()>>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("캐시 데이터베이스를 열 수 없습니다: {0}")]
    Open(rusqlite::Error),
    #[error("캐시 쿼리 실패: {0}")]
    Query(rusqlite::Error),
}

pub struct TranslationCacheStore {
    #[cfg(test)]
    conn: Option<RefCell<Connection>>,
    db_path: Option<PathBuf>,
    memory: Arc<RwLock<HashMap<MemoryKey, String>>>,
    writer: Option<Sender<CacheWrite>>,
    puts_since_prune: Cell<u64>,
    clear_in_progress: Arc<AtomicBool>,
    prune_in_progress: Arc<AtomicBool>,
}

impl TranslationCacheStore {
    pub fn open(path: &Path) -> Self {
        match Self::open_inner(path) {
            Ok(conn) => {
                let memory = Arc::new(RwLock::new(Self::load_memory(&conn)));
                let clear_in_progress = Arc::new(AtomicBool::new(false));
                let prune_in_progress = Arc::new(AtomicBool::new(false));
                let writer = Some(Self::spawn_writer(
                    path,
                    Arc::clone(&memory),
                    Arc::clone(&clear_in_progress),
                    Arc::clone(&prune_in_progress),
                ));
                let store = Self {
                    #[cfg(test)]
                    conn: Some(RefCell::new(conn)),
                    db_path: Some(path.to_path_buf()),
                    memory,
                    writer,
                    puts_since_prune: Cell::new(0),
                    clear_in_progress,
                    prune_in_progress,
                };
                store.schedule_prune();
                store
            }
            Err(error) => {
                tracing::warn!("번역 캐시를 열 수 없어 캐싱 없이 진행합니다: {error}");
                Self {
                    #[cfg(test)]
                    conn: None,
                    db_path: None,
                    memory: Arc::new(RwLock::new(HashMap::new())),
                    writer: None,
                    puts_since_prune: Cell::new(0),
                    clear_in_progress: Arc::new(AtomicBool::new(false)),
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
        crate::translation::server_usage::initialize_schema(&conn).map_err(CacheError::Query)?;
        Ok(conn)
    }

    pub fn get(&self, key: &CacheKey) -> Option<String> {
        if self.clear_in_progress.load(Ordering::Acquire) {
            return None;
        }
        #[cfg(not(test))]
        {
            self.memory
                .read()
                .ok()
                .and_then(|memory| memory.get(&MemoryKey::from(key)).cloned())
        }
        #[cfg(test)]
        {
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
    }

    pub fn put(&self, key: &CacheKey, translation: &str) {
        if self.clear_in_progress.load(Ordering::Acquire) {
            return;
        }
        if self.prune_in_progress.load(Ordering::Acquire) {
            return;
        }
        let now = Self::now_secs();
        if let Ok(mut memory) = self.memory.write() {
            memory.insert(MemoryKey::from(key), translation.to_string());
        }
        let Some(writer) = self.writer.as_ref() else {
            return;
        };
        #[cfg(test)]
        let (ack_sender, ack_receiver) = mpsc::channel();
        #[cfg(not(test))]
        let ack_sender = None;
        #[cfg(test)]
        let ack_sender = Some(ack_sender);
        if writer
            .send(CacheWrite::Put {
                key: key.clone(),
                translation: translation.to_string(),
                updated_at: now,
                ack: ack_sender,
            })
            .is_err()
        {
            tracing::warn!("번역 캐시 백그라운드 저장 큐가 닫혔습니다");
            return;
        }
        #[cfg(test)]
        let _ = ack_receiver.recv();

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
        let Some(_path) = self.db_path.as_ref() else {
            return;
        };
        if self
            .clear_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        if let Ok(mut memory) = self.memory.write() {
            memory.clear();
        }
        let Some(writer) = self.writer.as_ref() else {
            self.clear_in_progress.store(false, Ordering::Release);
            return;
        };
        #[cfg(test)]
        let (ack_sender, ack_receiver) = mpsc::channel();
        #[cfg(not(test))]
        let ack_sender = None;
        #[cfg(test)]
        let ack_sender = Some(ack_sender);
        if writer.send(CacheWrite::Clear { ack: ack_sender }).is_err() {
            self.clear_in_progress.store(false, Ordering::Release);
            tracing::warn!("번역 캐시 비우기 큐가 닫혔습니다");
        } else {
            #[cfg(test)]
            let _ = ack_receiver.recv();
        }
    }

    fn load_memory(conn: &Connection) -> HashMap<MemoryKey, String> {
        let mut memory = HashMap::new();
        let Ok(mut statement) = conn.prepare(
            "SELECT engine_id, source_lang, target_lang, original, translation
             FROM translation_cache",
        ) else {
            return memory;
        };
        let Ok(rows) = statement.query_map([], |row| {
            Ok((
                MemoryKey {
                    engine_id: row.get(0)?,
                    source_lang: row.get(1)?,
                    target_lang: row.get(2)?,
                    original: row.get(3)?,
                },
                row.get::<_, String>(4)?,
            ))
        }) else {
            return memory;
        };
        for row in rows.flatten() {
            memory.insert(row.0, row.1);
        }
        memory
    }

    fn spawn_writer(
        path: &Path,
        memory: Arc<RwLock<HashMap<MemoryKey, String>>>,
        clear_in_progress: Arc<AtomicBool>,
        prune_in_progress: Arc<AtomicBool>,
    ) -> Sender<CacheWrite> {
        let (sender, receiver) = mpsc::channel();
        let path = path.to_path_buf();
        let _ = std::thread::Builder::new()
            .name("anemone-cache-writer".to_string())
            .spawn(move || {
                let Ok(conn) = Connection::open(&path) else {
                    tracing::warn!("번역 캐시 백그라운드 연결을 열 수 없습니다");
                    return;
                };
                if let Err(error) = conn.busy_timeout(VACUUM_BUSY_TIMEOUT) {
                    tracing::warn!("번역 캐시 백그라운드 busy_timeout 설정 실패: {error}");
                    return;
                }
                for command in receiver {
                    match command {
                        CacheWrite::Put {
                            key,
                            translation,
                            updated_at,
                            ack,
                        } => {
                            let result = conn.execute(
                                "INSERT INTO translation_cache
                                 (engine_id, source_lang, target_lang, original, translation, updated_at)
                                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                                 ON CONFLICT(engine_id, source_lang, target_lang, original)
                                 DO UPDATE SET translation = excluded.translation,
                                               updated_at = excluded.updated_at",
                                params![
                                    key.engine_id,
                                    key.source_lang,
                                    key.target_lang,
                                    key.original,
                                    translation,
                                    updated_at
                                ],
                            );
                            if let Err(error) = result {
                                tracing::warn!("번역 캐시 백그라운드 저장 실패: {error}");
                            }
                            if let Some(ack) = ack {
                                let _ = ack.send(());
                            }
                        }
                        CacheWrite::Clear { ack } => {
                            let result = conn
                                .execute("DELETE FROM translation_cache", [])
                                .and_then(|_| conn.execute("VACUUM", []).map(|_| ()));
                            if let Ok(mut current) = memory.write() {
                                current.clear();
                            }
                            clear_in_progress.store(false, Ordering::Release);
                            if let Err(error) = result {
                                tracing::warn!("번역 캐시 비우기 실패: {error}");
                            }
                            if let Some(ack) = ack {
                                let _ = ack.send(());
                            }
                        }
                        CacheWrite::Prune { now, ack } => {
                            Self::prune_connection(&conn, now);
                            if let Ok(mut current) = memory.write() {
                                *current = Self::load_memory(&conn);
                            }
                            prune_in_progress.store(false, Ordering::Release);
                            if let Some(ack) = ack {
                                let _ = ack.send(());
                            }
                        }
                    }
                }
                drop(memory);
            });
        sender
    }

    fn schedule_prune(&self) {
        if self
            .prune_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let Some(writer) = self.writer.as_ref() else {
            self.prune_in_progress.store(false, Ordering::Release);
            return;
        };
        #[cfg(test)]
        let (ack_sender, ack_receiver) = mpsc::channel();
        #[cfg(not(test))]
        let ack_sender = None;
        #[cfg(test)]
        let ack_sender = Some(ack_sender);
        if writer
            .send(CacheWrite::Prune {
                now: Self::now_secs(),
                ack: ack_sender,
            })
            .is_err()
        {
            self.prune_in_progress.store(false, Ordering::Release);
        } else {
            #[cfg(test)]
            let _ = ack_receiver.recv();
        }
    }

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
