use std::sync::Arc;

use crate::config::TextAlign;

use super::MeasureSlot;
use super::style::TextRenderStyle;
use windows::Win32::{
    Foundation::RECT,
    Graphics::{Direct2D::*, DirectWrite::*},
};

#[derive(Clone, Eq, PartialEq, Hash)]
pub(super) struct TextLayoutKey {
    pub(super) text: Arc<str>,
    pub(super) font_face: Arc<str>,
    pub(super) font_size: i32,
    pub(super) font_style: u8,
    pub(super) text_align: TextAlign,
    pub(super) max_width_bits: u32,
    pub(super) max_height_bits: u32,
}

pub(super) struct LayoutKeyRef<'a> {
    pub(super) text: &'a str,
    pub(super) font_face: &'a str,
    pub(super) font_size: i32,
    pub(super) font_style: u8,
    pub(super) text_align: TextAlign,
    pub(super) max_width_bits: u32,
    pub(super) max_height_bits: u32,
}

impl<'a> LayoutKeyRef<'a> {
    pub(super) fn from_style(
        text: &'a str,
        style: &'a TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Self {
        Self {
            text,
            font_face: &style.font_face,
            font_size: style.font_size,
            font_style: style.font_style,
            text_align: style.text_align,
            max_width_bits: max_width.to_bits(),
            max_height_bits: max_height.to_bits(),
        }
    }

    pub(super) fn matches(&self, key: &TextLayoutKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.text_align == key.text_align
            && self.max_width_bits == key.max_width_bits
            && self.max_height_bits == key.max_height_bits
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    pub(super) fn matches_ignoring_max_height(&self, key: &TextLayoutKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.text_align == key.text_align
            && self.max_width_bits == key.max_width_bits
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    pub(super) fn to_owned(&self) -> TextLayoutKey {
        TextLayoutKey {
            text: Arc::from(self.text),
            font_face: Arc::from(self.font_face),
            font_size: self.font_size,
            font_style: self.font_style,
            text_align: self.text_align,
            max_width_bits: self.max_width_bits,
            max_height_bits: self.max_height_bits,
        }
    }
}

#[derive(Clone, Eq, PartialEq, Hash)]
pub(super) struct MeasureKey {
    pub(super) text: Arc<str>,
    pub(super) font_face: Arc<str>,
    pub(super) font_size: i32,
    pub(super) font_style: u8,
    pub(super) text_align: TextAlign,
    pub(super) max_width_bits: u32,
}

pub(super) struct MeasureKeyRef<'a> {
    pub(super) text: &'a str,
    pub(super) font_face: &'a str,
    pub(super) font_size: i32,
    pub(super) font_style: u8,
    pub(super) text_align: TextAlign,
    pub(super) max_width_bits: u32,
}

impl<'a> MeasureKeyRef<'a> {
    pub(super) fn from_style(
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

    pub(super) fn matches(&self, key: &MeasureKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.text_align == key.text_align
            && self.max_width_bits == key.max_width_bits
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    pub(super) fn to_owned(&self) -> MeasureKey {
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

pub(super) struct MeasureCacheEntry {
    pub(super) key: MeasureKey,
    pub(super) height: f32,
}

pub(super) struct UnusedSlotTracker {
    paints: [u8; MeasureSlot::COUNT],
}

impl UnusedSlotTracker {
    pub(super) const GRACE: u8 = 16;

    pub(super) fn new() -> Self {
        Self {
            paints: [0; MeasureSlot::COUNT],
        }
    }

    pub(super) fn record(&mut self, used: [bool; MeasureSlot::COUNT]) -> [bool; MeasureSlot::COUNT] {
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

pub(super) struct MeasureCache {
    entries: [Option<MeasureCacheEntry>; MeasureSlot::COUNT],
}

impl MeasureCache {
    pub(super) fn new() -> Self {
        Self {
            entries: [const { None }; MeasureSlot::COUNT],
        }
    }

    pub(super) fn get(&self, slot: MeasureSlot, key: &MeasureKeyRef<'_>) -> Option<f32> {
        self.entries[slot as usize]
            .as_ref()
            .filter(|entry| key.matches(&entry.key))
            .map(|entry| entry.height)
    }

    pub(super) fn insert(&mut self, slot: MeasureSlot, key: MeasureKey, height: f32) {
        self.entries[slot as usize] = Some(MeasureCacheEntry { key, height });
    }
}

pub(super) struct TextLayoutCache {
    pub(super) key: TextLayoutKey,
    pub(super) layout: IDWriteTextLayout,
    pub(super) outline: Option<ID2D1PathGeometry>,
}

#[derive(Clone, Eq, PartialEq, Hash)]
pub(super) struct OutlineBitmapKey {
    pub(super) text: Arc<str>,
    pub(super) font_face: Arc<str>,
    pub(super) font_size: i32,
    pub(super) font_style: u8,
    pub(super) text_align: TextAlign,
    pub(super) max_width_bits: u32,
    pub(super) max_height_bits: u32,
    pub(super) outline1_size: i32,
    pub(super) outline1_color: u32,
    pub(super) outline2_size: i32,
    pub(super) outline2_color: u32,
    pub(super) shadow_enabled: bool,
    pub(super) shadow_color: u32,
    pub(super) shadow_offset_x: i32,
    pub(super) shadow_offset_y: i32,
}

pub(super) struct OutlineBitmapKeyRef<'a> {
    pub(super) text: &'a str,
    pub(super) font_face: &'a str,
    pub(super) font_size: i32,
    pub(super) font_style: u8,
    pub(super) text_align: TextAlign,
    pub(super) max_width_bits: u32,
    pub(super) max_height_bits: u32,
    pub(super) outline1_size: i32,
    pub(super) outline1_color: u32,
    pub(super) outline2_size: i32,
    pub(super) outline2_color: u32,
    pub(super) shadow_enabled: bool,
    pub(super) shadow_color: u32,
    pub(super) shadow_offset_x: i32,
    pub(super) shadow_offset_y: i32,
}

impl<'a> OutlineBitmapKeyRef<'a> {
    pub(super) fn from_style(
        text: &'a str,
        style: &'a TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Self {
        let effects = EffectiveOutlineStyle::from_style(style);
        Self {
            text,
            font_face: &style.font_face,
            font_size: style.font_size,
            font_style: style.font_style,
            text_align: style.text_align,
            max_width_bits: max_width.to_bits(),
            max_height_bits: max_height.to_bits(),
            outline1_size: effects.outline1_size,
            outline1_color: effects.outline1_color,
            outline2_size: effects.outline2_size,
            outline2_color: effects.outline2_color,
            shadow_enabled: effects.has_shadow,
            shadow_color: effects.shadow_color,
            shadow_offset_x: effects.shadow_offset_x,
            shadow_offset_y: effects.shadow_offset_y,
        }
    }

    pub(super) fn matches(&self, key: &OutlineBitmapKey) -> bool {
        self.font_size == key.font_size
            && self.font_style == key.font_style
            && self.text_align == key.text_align
            && self.max_width_bits == key.max_width_bits
            && self.max_height_bits == key.max_height_bits
            && self.outline1_size == key.outline1_size
            && self.outline1_color == key.outline1_color
            && self.outline2_size == key.outline2_size
            && self.outline2_color == key.outline2_color
            && self.shadow_enabled == key.shadow_enabled
            && self.shadow_color == key.shadow_color
            && self.shadow_offset_x == key.shadow_offset_x
            && self.shadow_offset_y == key.shadow_offset_y
            && self.text == &*key.text
            && self.font_face == &*key.font_face
    }

    #[cfg(test)]
    pub(super) fn to_owned(&self) -> OutlineBitmapKey {
        OutlineBitmapKey {
            text: Arc::from(self.text),
            font_face: Arc::from(self.font_face),
            font_size: self.font_size,
            font_style: self.font_style,
            text_align: self.text_align,
            max_width_bits: self.max_width_bits,
            max_height_bits: self.max_height_bits,
            outline1_size: self.outline1_size,
            outline1_color: self.outline1_color,
            outline2_size: self.outline2_size,
            outline2_color: self.outline2_color,
            shadow_enabled: self.shadow_enabled,
            shadow_color: self.shadow_color,
            shadow_offset_x: self.shadow_offset_x,
            shadow_offset_y: self.shadow_offset_y,
        }
    }

    pub(super) fn to_owned_reusing_layout(&self, layout_key: &TextLayoutKey) -> OutlineBitmapKey {
        debug_assert!(
            LayoutKeyRef {
                text: self.text,
                font_face: self.font_face,
                font_size: self.font_size,
                font_style: self.font_style,
                text_align: self.text_align,
                max_width_bits: self.max_width_bits,
                max_height_bits: layout_key.max_height_bits,
            }
            .matches_ignoring_max_height(layout_key)
        );
        OutlineBitmapKey {
            text: Arc::clone(&layout_key.text),
            font_face: Arc::clone(&layout_key.font_face),
            font_size: self.font_size,
            font_style: self.font_style,
            text_align: self.text_align,
            max_width_bits: self.max_width_bits,
            max_height_bits: self.max_height_bits,
            outline1_size: self.outline1_size,
            outline1_color: self.outline1_color,
            outline2_size: self.outline2_size,
            outline2_color: self.outline2_color,
            shadow_enabled: self.shadow_enabled,
            shadow_color: self.shadow_color,
            shadow_offset_x: self.shadow_offset_x,
            shadow_offset_y: self.shadow_offset_y,
        }
    }
}

pub(super) struct HitTestKey {
    pub(super) layout: TextLayoutKey,
    origin_x_bits: u32,
    origin_y_bits: u32,
    inflate_bits: u32,
}

pub(super) struct HitTestKeyRef<'a> {
    layout: LayoutKeyRef<'a>,
    origin_x_bits: u32,
    origin_y_bits: u32,
    inflate_bits: u32,
}

impl<'a> HitTestKeyRef<'a> {
    pub(super) fn from_style(
        text: &'a str,
        style: &'a TextRenderStyle,
        origin_x: f32,
        origin_y: f32,
        max_width: f32,
        max_height: f32,
        inflate: f32,
    ) -> Self {
        Self {
            layout: LayoutKeyRef::from_style(text, style, max_width, max_height),
            origin_x_bits: origin_x.to_bits(),
            origin_y_bits: origin_y.to_bits(),
            inflate_bits: inflate.to_bits(),
        }
    }

    pub(super) fn matches(&self, key: &HitTestKey) -> bool {
        self.layout.matches(&key.layout)
            && self.origin_x_bits == key.origin_x_bits
            && self.origin_y_bits == key.origin_y_bits
            && self.inflate_bits == key.inflate_bits
    }

    pub(super) fn to_owned_reusing_layout(&self, layout: &TextLayoutKey) -> HitTestKey {
        debug_assert!(self.layout.matches(layout));
        HitTestKey {
            layout: layout.clone(),
            origin_x_bits: self.origin_x_bits,
            origin_y_bits: self.origin_y_bits,
            inflate_bits: self.inflate_bits,
        }
    }
}

pub(super) struct HitTestCache {
    pub(super) key: HitTestKey,
    pub(super) rects: Vec<RECT>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EffectiveOutlineStyle {
    pub(super) outline1_size: i32,
    pub(super) outline1_color: u32,
    pub(super) outline2_size: i32,
    pub(super) outline2_color: u32,
    pub(super) outline_total: i32,
    pub(super) has_shadow: bool,
    pub(super) shadow_color: u32,
    pub(super) shadow_offset_x: i32,
    pub(super) shadow_offset_y: i32,
}

impl EffectiveOutlineStyle {
    pub(super) fn from_style(style: &TextRenderStyle) -> Self {
        let outline1_size = style.outline1_size.max(0);
        let outline2_size = style.outline2_size.max(0);
        let outline_total = outline1_size.saturating_add(outline2_size);
        let has_shadow =
            style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0);
        Self {
            outline1_size,
            outline1_color: if outline1_size > 0 {
                style.outline1_color
            } else {
                0
            },
            outline2_size,
            outline2_color: if outline2_size > 0 {
                style.outline2_color
            } else {
                0
            },
            outline_total,
            has_shadow,
            shadow_color: if has_shadow { style.shadow_color } else { 0 },
            shadow_offset_x: if has_shadow { style.shadow_offset_x } else { 0 },
            shadow_offset_y: if has_shadow { style.shadow_offset_y } else { 0 },
        }
    }
}

pub(super) struct OutlineBitmap {
    pub(super) key: OutlineBitmapKey,
    pub(super) bitmap: ID2D1Bitmap,
    pub(super) layout: IDWriteTextLayout,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) pad_left: f32,
    pub(super) pad_top: f32,
}

pub(super) struct MissTracker {
    rings: [u16; MeasureSlot::COUNT],
    filled: [u8; MeasureSlot::COUNT],
    pub(super) threshold: u8,
    last_keys: [Option<OutlineBitmapKey>; MeasureSlot::COUNT],
}

impl MissTracker {
    const WINDOW: u8 = 8;
    const DEFAULT_THRESHOLD: u8 = 5;
    const RING_MASK: u16 = (1u16 << Self::WINDOW) - 1;

    pub(super) fn new() -> Self {
        Self {
            rings: [0; MeasureSlot::COUNT],
            filled: [0; MeasureSlot::COUNT],
            threshold: Self::resolve_threshold(),
            last_keys: [const { None }; MeasureSlot::COUNT],
        }
    }

    pub(super) fn last_key(&self, slot: MeasureSlot) -> Option<&OutlineBitmapKey> {
        self.last_keys[slot as usize].as_ref()
    }

    pub(super) fn set_last_key(&mut self, slot: MeasureSlot, key: Option<OutlineBitmapKey>) {
        self.last_keys[slot as usize] = key;
    }

    pub(super) fn reset(&mut self, slot: MeasureSlot) {
        self.rings[slot as usize] = 0;
        self.filled[slot as usize] = 0;
        self.last_keys[slot as usize] = None;
    }

    pub(super) fn resolve_threshold() -> u8 {
        std::env::var("ANEMONE_MISS_THRESHOLD")
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .filter(|&v| (1..=Self::WINDOW).contains(&v))
            .unwrap_or(Self::DEFAULT_THRESHOLD)
    }

    pub(super) fn record(&mut self, slot: MeasureSlot, miss: bool) {
        let ring = &mut self.rings[slot as usize];
        *ring = ((*ring << 1) & Self::RING_MASK) | (miss as u16);
        let filled = &mut self.filled[slot as usize];
        if *filled < Self::WINDOW {
            *filled += 1;
        }
    }

    pub(super) fn is_overloaded(&self, slot: MeasureSlot) -> bool {
        self.filled[slot as usize] >= Self::WINDOW
            && self.rings[slot as usize].count_ones() as u8 >= self.threshold
    }
}

#[cfg(test)]
#[path = "../../tests/unit/d2d/cache.rs"]
mod tests;
