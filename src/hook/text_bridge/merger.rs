use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HookSource {
    pub address: u64,
    pub context: u64,
    pub subcontext: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookText {
    pub source: HookSource,
    pub hook_name: String,
    pub text: String,
    pub full_string: bool,
}

#[derive(Debug, Default)]
pub struct TextMerger {
    window_ms: u64,
    pending: HashMap<HookSource, PendingText>,
}

const MAX_BUFFER_CHARS: usize = 3000;

#[derive(Debug)]
struct PendingText {
    text: String,
    hook_name: String,
    last_seen: Instant,
    full_string: bool,
}

impl PendingText {
    fn into_hook_text(self, source: HookSource) -> HookText {
        HookText {
            source,
            hook_name: self.hook_name,
            text: self.text.trim().to_string(),
            full_string: self.full_string,
        }
    }
}

impl TextMerger {
    pub fn new(window_ms: u64) -> Self {
        Self {
            window_ms,
            pending: HashMap::new(),
        }
    }

    pub fn set_window_ms(&mut self, window_ms: u64) {
        self.window_ms = window_ms;
    }

    #[cfg(test)]
    pub fn window_ms(&self) -> u64 {
        self.window_ms
    }

    #[cfg(test)]
    pub fn submit(&mut self, event: HookText) -> Vec<HookText> {
        self.submit_at(event, Instant::now())
    }

    pub fn submit_at(&mut self, event: HookText, received_at: Instant) -> Vec<HookText> {
        let source = event.source;
        let window = Duration::from_millis(self.window_ms);
        let expired = self
            .pending
            .get(&source)
            .is_some_and(|pending| {
                self.window_ms > 0
                    && received_at
                        .checked_duration_since(pending.last_seen)
                        .is_some_and(|gap| gap >= window)
            })
            .then(|| self.pending.remove(&source))
            .flatten()
            .map(|pending| pending.into_hook_text(source));
        let full_string = event.full_string;
        let pending = match self.pending.entry(source) {
            Entry::Occupied(slot) => {
                let pending = slot.into_mut();
                pending.hook_name = event.hook_name;
                pending.last_seen = received_at;
                pending.full_string = full_string;
                pending
            }
            Entry::Vacant(slot) => slot.insert(PendingText {
                text: String::new(),
                hook_name: event.hook_name,
                last_seen: received_at,
                full_string,
            }),
        };
        pending.text.push_str(&event.text);
        if full_string && event.text.encode_utf16().nth(1).is_some() {
            pending.text.push('\n');
        }
        expired.into_iter().collect()
    }

    pub fn flush_expired(&mut self) -> Vec<HookText> {
        let now = Instant::now();
        let window = Duration::from_millis(self.window_ms);
        let expired: Vec<HookSource> = self
            .pending
            .iter()
            .filter(|(_, pending)| {
                now.duration_since(pending.last_seen) >= window
                    || pending.text.chars().count() > MAX_BUFFER_CHARS
            })
            .map(|(source, _)| *source)
            .collect();
        expired
            .into_iter()
            .filter_map(|source| {
                self.pending
                    .remove(&source)
                    .map(|pending| pending.into_hook_text(source))
            })
            .collect()
    }

    pub fn drain_all(&mut self) -> Vec<HookText> {
        self.pending
            .drain()
            .map(|(source, pending)| pending.into_hook_text(source))
            .collect()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/text_bridge/merger.rs"]
mod tests;
