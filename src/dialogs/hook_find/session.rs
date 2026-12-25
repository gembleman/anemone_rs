use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::view::{StreamLabel, StreamView, append_fits, update_stream_indexed};
use crate::hook::pipe_client::FoundHook;
use crate::hook::text_bridge::{HookSource, HookText};

pub(super) const MAX_CANDIDATES: usize = 512;
const SEARCH_IN_FLIGHT_GRACE_MS: u64 = 1_000;
pub(super) const SEARCH_IN_FLIGHT: Duration =
    Duration::from_millis(30_000 + SEARCH_IN_FLIGHT_GRACE_MS);

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) enum Connection {
    #[default]
    Disconnected,
    Connecting,
    UpdatingFiles,
    Connected(String),
    Detaching,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PreviewUpdate {
    Keep,
    Append(String),
    Replace,
}

#[derive(Debug)]
pub(super) struct StreamUpdate {
    pub(super) index: usize,
    pub(super) label: StreamLabel,
    pub(super) preview: PreviewUpdate,
}

#[derive(Debug, Default)]
pub(super) struct HookSession {
    pub(super) connection: Connection,
    pub(super) streams: Vec<StreamView>,
    pub(super) stream_indices: HashMap<HookSource, usize>,
    pub(super) candidates: Vec<FoundHook>,
    pub(super) installed_candidate: Option<u64>,
    pub(super) installed_manual: Option<u64>,
    pub(super) previewed: Option<HookSource>,
    pub(super) search_generation: u64,
    pub(super) search_in_flight_until: Option<Instant>,
}

impl HookSession {
    pub(super) fn is_connected(&self) -> bool {
        matches!(self.connection, Connection::Connected(_))
    }

    pub(super) fn clear_data(&mut self) {
        *self = Self {
            connection: std::mem::take(&mut self.connection),
            search_generation: self.search_generation,
            ..Self::default()
        };
    }

    pub(super) fn shown_index(&self, selected: Option<HookSource>) -> Option<usize> {
        let source = self.previewed.or(selected)?;
        self.stream_indices.get(&source).copied()
    }

    pub(super) fn observe(
        &mut self,
        text: HookText,
        selected: Option<HookSource>,
    ) -> Option<StreamUpdate> {
        let source = text.source;
        let previous_chars = self
            .stream_indices
            .get(&source)
            .and_then(|&index| self.streams.get(index))
            .map(|stream| stream.history.chars().count());
        let line = text.text.replace('\n', "\r\n");
        let (index, label) =
            update_stream_indexed(&mut self.streams, &mut self.stream_indices, text)?;
        let preview = if self.previewed.or(selected) != Some(source) {
            PreviewUpdate::Keep
        } else {
            match previous_chars {
                Some(previous) if append_fits(previous, &line) => {
                    let separator = if previous == 0 { "" } else { "\r\n" };
                    PreviewUpdate::Append(format!("{separator}{line}"))
                }
                _ => PreviewUpdate::Replace,
            }
        };
        Some(StreamUpdate {
            index,
            label,
            preview,
        })
    }

    pub(super) fn begin_search(&mut self, now: Instant) -> Option<u64> {
        if self.search_in_flight_until.is_some_and(|until| now < until) {
            return None;
        }
        self.search_generation = self.search_generation.wrapping_add(1);
        self.search_in_flight_until = Some(now + SEARCH_IN_FLIGHT);
        self.candidates.clear();
        Some(self.search_generation)
    }

    pub(super) fn add_candidate(&mut self, generation: u64, found: FoundHook) -> bool {
        if generation != self.search_generation
            || self.candidates.len() >= MAX_CANDIDATES
            || self
                .candidates
                .iter()
                .any(|old| old.hook_address == found.hook_address)
        {
            return false;
        }
        self.candidates.push(found);
        true
    }
}

thread_local! {
    static SESSION: RefCell<HookSession> = RefCell::new(HookSession::default());
}

pub(super) fn with_session<R>(f: impl FnOnce(&mut HookSession) -> R) -> R {
    SESSION.with(|session| f(&mut session.borrow_mut()))
}
