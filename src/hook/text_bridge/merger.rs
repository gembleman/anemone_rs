use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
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
    deadlines: BinaryHeap<(Reverse<Instant>, HookSource)>,
    over_limit: HashSet<HookSource>,
}

const MAX_BUFFER_CHARS: usize = 3000;

#[derive(Debug)]
struct PendingText {
    text: String,
    hook_name: String,
    last_seen: Instant,
    full_string: bool,
    char_count: usize,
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
            deadlines: BinaryHeap::new(),
            over_limit: HashSet::new(),
        }
    }

    pub fn set_window_ms(&mut self, window_ms: u64) {
        self.window_ms = window_ms;
        self.deadlines.clear();
        if window_ms > 0 {
            let window = Duration::from_millis(window_ms);
            self.deadlines.extend(
                self.pending
                    .iter()
                    .map(|(&source, pending)| (Reverse(pending.last_seen + window), source)),
            );
        }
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
            .then(|| {
                self.over_limit.remove(&source);
                self.pending.remove(&source)
            })
            .flatten()
            .map(|pending| pending.into_hook_text(source));
        let full_string = event.full_string;
        let overlong = {
            let pending = match self.pending.entry(source) {
                Entry::Occupied(slot) => {
                    let pending = slot.into_mut();
                    pending.hook_name = event.hook_name;
                    pending.last_seen = received_at;
                    pending.full_string = full_string;
                    pending.char_count = pending
                        .char_count
                        .saturating_add(event.text.chars().count());
                    pending
                }
                Entry::Vacant(slot) => slot.insert(PendingText {
                    text: String::new(),
                    hook_name: event.hook_name,
                    last_seen: received_at,
                    full_string,
                    char_count: event.text.chars().count(),
                }),
            };
            pending.text.push_str(&event.text);
            if full_string && event.text.encode_utf16().nth(1).is_some() {
                pending.text.push('\n');
            }
            pending.char_count > MAX_BUFFER_CHARS
        };
        if self.window_ms > 0 {
            self.deadlines.push((Reverse(received_at + window), source));
        }
        if overlong {
            self.over_limit.insert(source);
        }
        expired.into_iter().collect()
    }

    pub fn flush_expired(&mut self) -> Vec<HookText> {
        let now = Instant::now();
        let window = Duration::from_millis(self.window_ms);
        let mut expired = Vec::new();
        while let Some(&(Reverse(deadline), source)) = self.deadlines.peek() {
            if deadline > now {
                break;
            }
            self.deadlines.pop();
            let Some(pending) = self.pending.get(&source) else {
                continue;
            };
            if pending.last_seen + window != deadline {
                continue;
            }
            if let Some(pending) = self.pending.remove(&source) {
                self.over_limit.remove(&source);
                expired.push(pending.into_hook_text(source));
            }
        }
        if self.window_ms == 0 {
            expired.extend(
                self.pending
                    .drain()
                    .map(|(source, pending)| pending.into_hook_text(source)),
            );
        }
        for source in self.over_limit.drain() {
            if let Some(pending) = self.pending.remove(&source) {
                expired.push(pending.into_hook_text(source));
            }
        }
        expired
    }

    pub fn drain_all(&mut self) -> Vec<HookText> {
        self.deadlines.clear();
        self.over_limit.clear();
        self.pending
            .drain()
            .map(|(source, pending)| pending.into_hook_text(source))
            .collect()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/hook/text_bridge/merger.rs"]
mod tests;
