use super::super::MeasureSlot;
use super::outline_bitmap::OutlineBitmapKey;

pub(in crate::d2d) struct UnusedSlotTracker {
    paints: [u8; MeasureSlot::COUNT],
}

impl UnusedSlotTracker {
    pub(in crate::d2d) const GRACE: u8 = 16;

    pub(in crate::d2d) fn new() -> Self {
        Self {
            paints: [0; MeasureSlot::COUNT],
        }
    }

    pub(in crate::d2d) fn record(
        &mut self,
        used: [bool; MeasureSlot::COUNT],
    ) -> [bool; MeasureSlot::COUNT] {
        let mut to_prune = [false; MeasureSlot::COUNT];
        for (slot, is_used) in MeasureSlot::ALL.into_iter().zip(used) {
            if is_used {
                self.paints[slot as usize] = 0;
                continue;
            }
            self.paints[slot as usize] = self.paints[slot as usize].saturating_add(1);
            if self.paints[slot as usize] >= Self::GRACE {
                self.paints[slot as usize] = 0;
                to_prune[slot as usize] = true;
            }
        }
        to_prune
    }
}

pub(in crate::d2d) struct MissTracker {
    rings: [u16; MeasureSlot::COUNT],
    filled: [u8; MeasureSlot::COUNT],
    pub(in crate::d2d) threshold: u8,
    last_keys: [Option<OutlineBitmapKey>; MeasureSlot::COUNT],
}

impl MissTracker {
    const WINDOW: u8 = 8;
    const DEFAULT_THRESHOLD: u8 = 5;
    const RING_MASK: u16 = (1u16 << Self::WINDOW) - 1;

    pub(in crate::d2d) fn new() -> Self {
        Self {
            rings: [0; MeasureSlot::COUNT],
            filled: [0; MeasureSlot::COUNT],
            threshold: Self::resolve_threshold(),
            last_keys: [const { None }; MeasureSlot::COUNT],
        }
    }

    pub(in crate::d2d) fn last_key(&self, slot: MeasureSlot) -> Option<&OutlineBitmapKey> {
        self.last_keys[slot as usize].as_ref()
    }

    pub(in crate::d2d) fn set_last_key(
        &mut self,
        slot: MeasureSlot,
        key: Option<OutlineBitmapKey>,
    ) {
        self.last_keys[slot as usize] = key;
    }

    pub(in crate::d2d) fn reset(&mut self, slot: MeasureSlot) {
        self.rings[slot as usize] = 0;
        self.filled[slot as usize] = 0;
        self.last_keys[slot as usize] = None;
    }

    pub(in crate::d2d) fn resolve_threshold() -> u8 {
        std::env::var("ANEMONE_MISS_THRESHOLD")
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .filter(|&v| (1..=Self::WINDOW).contains(&v))
            .unwrap_or(Self::DEFAULT_THRESHOLD)
    }

    pub(in crate::d2d) fn record(&mut self, slot: MeasureSlot, miss: bool) {
        let ring = &mut self.rings[slot as usize];
        *ring = ((*ring << 1) & Self::RING_MASK) | (miss as u16);
        let filled = &mut self.filled[slot as usize];
        if *filled < Self::WINDOW {
            *filled += 1;
        }
    }

    pub(in crate::d2d) fn is_overloaded(&self, slot: MeasureSlot) -> bool {
        self.filled[slot as usize] >= Self::WINDOW
            && self.rings[slot as usize].count_ones() as u8 >= self.threshold
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/d2d/cache/tracker.rs"]
mod tests;
