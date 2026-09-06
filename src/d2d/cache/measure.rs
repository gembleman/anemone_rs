use std::sync::Arc;

use crate::config::TextAlign;

use super::super::MeasureSlot;
use super::super::style::TextRenderStyle;

#[derive(Clone, Eq, PartialEq, Hash)]
pub(in crate::d2d) struct MeasureKey {
    pub(in crate::d2d) text: Arc<str>,
    pub(in crate::d2d) font_face: Arc<str>,
    pub(in crate::d2d) font_size: i32,
    pub(in crate::d2d) font_style: u8,
    pub(in crate::d2d) text_align: TextAlign,
    pub(in crate::d2d) max_width_bits: u32,
}

pub(in crate::d2d) struct MeasureKeyRef<'a> {
    pub(in crate::d2d) text: &'a str,
    pub(in crate::d2d) font_face: &'a str,
    pub(in crate::d2d) font_size: i32,
    pub(in crate::d2d) font_style: u8,
    pub(in crate::d2d) text_align: TextAlign,
    pub(in crate::d2d) max_width_bits: u32,
}

impl<'a> MeasureKeyRef<'a> {
    pub(in crate::d2d) fn from_style(
        text: &'a str,
        style: &'a TextRenderStyle,
        max_width: f32,
    ) -> Self {
        Self {
            text,
            font_face: &style.font_face,
            font_size: style.font_size,
            font_style: style.font_style,
            text_align: style.text_align,
            max_width_bits: max_width.to_bits(),
        }
    }

    pub(in crate::d2d) fn matches(&self, key: &MeasureKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.text_align == key.text_align
            && self.max_width_bits == key.max_width_bits
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    pub(in crate::d2d) fn to_owned(&self) -> MeasureKey {
        MeasureKey {
            text: Arc::from(self.text),
            font_face: Arc::from(self.font_face),
            font_size: self.font_size,
            font_style: self.font_style,
            text_align: self.text_align,
            max_width_bits: self.max_width_bits,
        }
    }
}

pub(in crate::d2d) struct MeasureCacheEntry {
    pub(in crate::d2d) key: MeasureKey,
    pub(in crate::d2d) height: f32,
}

pub(in crate::d2d) struct MeasureCache {
    entries: [Option<MeasureCacheEntry>; MeasureSlot::COUNT],
}

impl MeasureCache {
    pub(in crate::d2d) fn new() -> Self {
        Self {
            entries: [const { None }; MeasureSlot::COUNT],
        }
    }

    pub(in crate::d2d) fn get(&self, slot: MeasureSlot, key: &MeasureKeyRef<'_>) -> Option<f32> {
        self.entries[slot as usize]
            .as_ref()
            .filter(|entry| key.matches(&entry.key))
            .map(|entry| entry.height)
    }

    pub(in crate::d2d) fn insert(&mut self, slot: MeasureSlot, key: MeasureKey, height: f32) {
        self.entries[slot as usize] = Some(MeasureCacheEntry { key, height });
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/d2d/cache/measure.rs"]
mod tests;
