use std::cell::Cell;
#[cfg(test)]
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::mpsc::{self, Receiver, Sender};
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
        sequence: u64,
        ack: Option<Sender<()>>,
    },
    Clear {
        ack: Option<Sender<()>>,
    },
    Prune {
        now: i64,
        ack: Option<Sender<()>>,
    },
    Flush {
        ack: Sender<()>,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("캐시 데이터베이스를 열 수 없습니다: {0}")]
    Open(rusqlite::Error),
    #[error("캐시 쿼리 실패: {0}")]
    Query(rusqlite::Error),
}

struct CachedTranslation {
    translation: String,
    sequence: u64,
}

type Memory = HashMap<MemoryKey, CachedTranslation>;

fn memory_key(row: &rusqlite::Row<'_>) -> rusqlite::Result<MemoryKey> {
    Ok(MemoryKey {
        engine_id: row.get(0)?,
        source_lang: row.get(1)?,
        target_lang: row.get(2)?,
        original: row.get(3)?,
    })
}

fn evict_pruned(memory: &RwLock<Memory>, pruned: &[MemoryKey], written: u64) {
    if pruned.is_empty() {
        return;
    }
    let Ok(mut memory) = memory.write() else {
        return;
    };
    for key in pruned {
        if memory
            .get(key)
            .is_some_and(|entry| entry.sequence <= written)
        {
            memory.remove(key);
        }
    }
}

pub struct TranslationCacheStore {
    #[cfg(test)]
    conn: Option<RefCell<Connection>>,
    memory: Arc<RwLock<Memory>>,
    writer: Option<Sender<CacheWrite>>,
    puts_since_prune: Cell<u64>,
    put_sequence: Cell<u64>,
}

impl TranslationCacheStore {
    pub fn open(path: &Path) -> Self {
        match Self::open_inner(path) {
            Ok(conn) => {
                let memory = Arc::new(RwLock::new(Self::load_memory(&conn)));
                let writer = Some(Self::spawn_writer(path, Arc::clone(&memory)));
                let store = Self {
                    #[cfg(test)]
                    conn: Some(RefCell::new(conn)),
                    memory,
                    writer,
                    puts_since_prune: Cell::new(0),
                    put_sequence: Cell::new(0),
                };
                store.schedule_prune();
                store
            }
            Err(error) => {
                tracing::warn!("번역 캐시를 열 수 없어 캐싱 없이 진행합니다: {error}");
                Self {
                    #[cfg(test)]
                    conn: None,
                    memory: Arc::new(RwLock::new(HashMap::new())),
                    writer: None,
                    puts_since_prune: Cell::new(0),
                    put_sequence: Cell::new(0),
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
        self.submit(|ack| CacheWrite::Prune { now, ack });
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
        #[cfg(not(test))]
        {
            self.memory.read().ok().and_then(|memory| {
                memory
                    .get(&MemoryKey::from(key))
                    .map(|entry| entry.translation.clone())
            })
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
        if self.writer.is_none() {
            return;
        }
        let now = Self::now_secs();
        let sequence = self.put_sequence.get() + 1;
        self.put_sequence.set(sequence);
        if let Ok(mut memory) = self.memory.write() {
            memory.insert(
                MemoryKey::from(key),
                CachedTranslation {
                    translation: translation.to_string(),
                    sequence,
                },
            );
        }
        let queued = self.submit(|ack| CacheWrite::Put {
            key: key.clone(),
            translation: translation.to_string(),
            updated_at: now,
            sequence,
            ack,
        });
        if !queued {
            tracing::warn!("번역 캐시 백그라운드 저장 큐가 닫혔습니다");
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
        if self.writer.is_none() {
            return;
        }
        if let Ok(mut memory) = self.memory.write() {
            memory.clear();
        }
        if !self.submit(|ack| CacheWrite::Clear { ack }) {
            tracing::warn!("번역 캐시 비우기 큐가 닫혔습니다");
        }
    }

    pub(crate) fn flush(&self) -> Option<Receiver<()>> {
        let (ack, flushed) = mpsc::channel();
        let writer = self.writer.as_ref()?;
        writer.send(CacheWrite::Flush { ack }).ok()?;
        Some(flushed)
    }

    fn submit(&self, command: impl FnOnce(Option<Sender<()>>) -> CacheWrite) -> bool {
        let Some(writer) = self.writer.as_ref() else {
            return false;
        };
        #[cfg(test)]
        let (ack_sender, ack_receiver) = mpsc::channel();
        #[cfg(not(test))]
        let ack_sender = None;
        #[cfg(test)]
        let ack_sender = Some(ack_sender);
        let queued = writer.send(command(ack_sender)).is_ok();
        #[cfg(test)]
        if queued {
            let _ = ack_receiver.recv();
        }
        queued
    }

    fn load_memory(conn: &Connection) -> Memory {
        let mut memory = HashMap::new();
        let Ok(mut statement) = conn.prepare(
            "SELECT engine_id, source_lang, target_lang, original, translation
             FROM translation_cache",
        ) else {
            return memory;
        };
        let Ok(rows) =
            statement.query_map([], |row| Ok((memory_key(row)?, row.get::<_, String>(4)?)))
        else {
            return memory;
        };
        for row in rows.flatten() {
            memory.insert(
                row.0,
                CachedTranslation {
                    translation: row.1,
                    sequence: 0,
                },
            );
        }
        memory
    }

    fn spawn_writer(path: &Path, memory: Arc<RwLock<Memory>>) -> Sender<CacheWrite> {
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
                let mut written = 0;
                for command in receiver {
                    match command {
                        CacheWrite::Put {
                            key,
                            translation,
                            updated_at,
                            sequence,
                            ack,
                        } => {
                            written = sequence;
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
                            if let Err(error) = result {
                                tracing::warn!("번역 캐시 비우기 실패: {error}");
                            }
                            if let Some(ack) = ack {
                                let _ = ack.send(());
                            }
                        }
                        CacheWrite::Flush { ack } => {
                            let _ = ack.send(());
                        }
                        CacheWrite::Prune { now, ack } => {
                            let pruned = Self::prune_connection(&conn, now);
                            evict_pruned(&memory, &pruned, written);
                            if let Some(ack) = ack {
                                let _ = ack.send(());
                            }
                        }
                    }
                }
            });
        sender
    }

    fn schedule_prune(&self) {
        let now = Self::now_secs();
        self.submit(|ack| CacheWrite::Prune { now, ack });
    }

    fn prune_connection(conn: &Connection, now: i64) -> Vec<MemoryKey> {
        let cutoff = now - CACHE_TTL_SECS;
        let mut pruned = match Self::delete_returning_keys(
            conn,
            "DELETE FROM translation_cache WHERE updated_at < ?1
             RETURNING engine_id, source_lang, target_lang, original",
            cutoff,
        ) {
            Ok(keys) => keys,
            Err(error) => {
                tracing::warn!("번역 캐시 TTL 정리 실패: {error}");
                return Vec::new();
            }
        };
        match Self::delete_returning_keys(
            conn,
            "DELETE FROM translation_cache
             WHERE rowid NOT IN (
                 SELECT rowid FROM translation_cache
                 ORDER BY updated_at DESC LIMIT ?1
             )
             RETURNING engine_id, source_lang, target_lang, original",
            CACHE_MAX_ROWS,
        ) {
            Ok(keys) => pruned.extend(keys),
            Err(error) => tracing::warn!("번역 캐시 상한 정리 실패: {error}"),
        }
        if !pruned.is_empty() {
            tracing::debug!(removed = pruned.len(), "translation cache prune");
        }
        pruned
    }

    fn delete_returning_keys(
        conn: &Connection,
        statement: &str,
        limit: i64,
    ) -> rusqlite::Result<Vec<MemoryKey>> {
        conn.prepare(statement)?
            .query_map([limit], memory_key)?
            .collect()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cache.rs"]
mod tests;
