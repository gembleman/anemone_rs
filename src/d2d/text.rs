use windows::{
    Win32::{
        Foundation::RECT,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
    },
    core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::{
    TextBox,
    cache::{
        EffectiveOutlineStyle, HitTestCache, HitTestKeyRef, MeasureKeyRef, OutlineBitmap,
        OutlineBitmapKey, OutlineBitmapKeyRef,
    },
    color::argb_to_color_f,
    renderer::D2DRenderer,
    style::TextRenderStyle,
};
use super::MeasureSlot;

#[derive(Clone, Copy, Debug, PartialEq)]
struct OutlineBitmapBounds {
    width: f32,
    height: f32,
    layout_origin_x: f32,
    layout_origin_y: f32,
}

#[allow(clippy::too_many_arguments)]
fn compute_outline_bitmap_bounds(
    content_width: f32,
    content_height: f32,
    overhang: DWRITE_OVERHANG_METRICS,
    outline_total: f32,
    shadow_dx: f32,
    shadow_dy: f32,
) -> OutlineBitmapBounds {
    let effect_left = outline_total + (-shadow_dx).max(0.0);
    let effect_top = outline_total + (-shadow_dy).max(0.0);
    let effect_right = outline_total + shadow_dx.max(0.0);
    let effect_bottom = outline_total + shadow_dy.max(0.0);
    let overhang_left = overhang.left.max(0.0);
    let overhang_top = overhang.top.max(0.0);
    let overhang_right = overhang.right.max(0.0);
    let overhang_bottom = overhang.bottom.max(0.0);
    let layout_origin_x = effect_left + overhang_left;
    let layout_origin_y = effect_top + overhang_top;

    OutlineBitmapBounds {
        width: (layout_origin_x + content_width.max(0.0) + overhang_right + effect_right)
            .ceil()
            .max(1.0),
        height: (layout_origin_y + content_height.max(0.0) + overhang_bottom + effect_bottom)
            .ceil()
            .max(1.0),
        layout_origin_x,
        layout_origin_y,
    }
}

impl D2DRenderer {
    pub fn measure_text_height(
        &mut self,
        slot: MeasureSlot,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
    ) -> Result<f32> {
        let key_ref = MeasureKeyRef::from_style(text, style, max_width);
        if let Some(height) = self.measure_cache.get(slot, &key_ref) {
            return Ok(height);
        }
        let layout = self.get_or_create_layout(
            slot,
            text,
            style,
            max_width,
            super::MEASURE_MAX_HEIGHT,
        )?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut metrics)?;
        }
        let height = metrics.height.max(style.font_size.max(1) as f32);
        self.measure_cache.insert(slot, key_ref.to_owned(), height);
        Ok(height)
    }

    pub fn draw_text(
        &mut self,
        target: &ID2D1RenderTarget,
        slot: MeasureSlot,
        text: &str,
        bbox: TextBox,
        style: &TextRenderStyle,
    ) -> Result<()> {
        let TextBox {
            x,
            y,
            max_width,
            max_height,
        } = bbox;
        let effects = EffectiveOutlineStyle::from_style(style);
        let has_shadow = effects.has_shadow;
        let has_outline = effects.outline_total > 0;

        if !has_outline && !has_shadow {
            let text_layout = self.get_or_create_layout(
                slot,
                text,
                style,
                max_width,
                super::MEASURE_MAX_HEIGHT,
            )?;
            unsafe {
                let text_brush = self.get_or_create_brush(target, style.color)?;
                target.DrawTextLayout(
                    Vector2::new(x, y),
                    &text_layout,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                );
            }
            return Ok(());
        }

        let key_ref = OutlineBitmapKeyRef::from_style(text, style, max_width, max_height);

        if self.miss_tracker.is_overloaded(slot) {
            self.outline_bitmap[slot as usize] = None;
            let hit = self
                .miss_tracker
                .last_key(slot)
                .is_some_and(|k| key_ref.matches(k));
            self.miss_tracker.record(slot, !hit);
            let result = self.draw_text_direct(target, slot, text, bbox, style);
            if !hit
                && result.is_ok()
                && let Some(layout) = self.text_cache[slot as usize].as_ref()
            {
                self.miss_tracker
                    .set_last_key(slot, Some(key_ref.to_owned_reusing_layout(&layout.key)));
            }
            return result;
        }

        let (hit, text_layout) = match self
            .ensure_outline_bitmap(slot, target, &key_ref, text, style, max_width)
        {
            Ok(bitmap) => bitmap,
            Err(error) => {
                tracing::warn!(
                    "outline bitmap build failed ({error}); falling back to direct rendering"
                );
                self.outline_bitmap[slot as usize] = None;
                self.miss_tracker.record(slot, true);
                let result = self.draw_text_direct(target, slot, text, bbox, style);
                if result.is_ok()
                    && let Some(layout) = self.text_cache[slot as usize].as_ref()
                {
                    self.miss_tracker
                        .set_last_key(slot, Some(key_ref.to_owned_reusing_layout(&layout.key)));
                }
                return result;
            }
        };
        self.miss_tracker.record(slot, !hit);
        let need_update_last = self
            .miss_tracker
            .last_key(slot)
            .is_none_or(|k| !key_ref.matches(k));
        if need_update_last {
            self.miss_tracker.set_last_key(
                slot,
                self.outline_bitmap[slot as usize]
                    .as_ref()
                    .map(|bitmap| bitmap.key.clone()),
            );
        }

        unsafe {
            if let Some(bm) = &self.outline_bitmap[slot as usize] {
                let dest_left = x - bm.pad_left;
                let dest_top = y - bm.pad_top;
                let dest = D2D_RECT_F {
                    left: dest_left,
                    top: dest_top,
                    right: dest_left + bm.width,
                    bottom: dest_top + bm.height,
                };
                target.DrawBitmap(
                    &bm.bitmap,
                    Some(&dest),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }

            let text_brush = self.get_or_create_brush(target, style.color)?;
            target.DrawTextLayout(
                Vector2::new(x, y),
                &text_layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }

        Ok(())
    }

    fn draw_text_direct(
        &mut self,
        target: &ID2D1RenderTarget,
        slot: MeasureSlot,
        text: &str,
        bbox: TextBox,
        style: &TextRenderStyle,
    ) -> Result<()> {
        let TextBox {
            x,
            y,
            max_width,
            max_height: _,
        } = bbox;
        let effects = EffectiveOutlineStyle::from_style(style);
        let outline_total = effects.outline_total;
        let has_shadow = effects.has_shadow;

        let _ = self.get_or_create_outline_geometry(
            slot,
            text,
            style,
            max_width,
            super::MEASURE_MAX_HEIGHT,
        )?;
        let text_layout = self
            .text_cache[slot as usize]
            .as_ref()
            .expect("layout cache populated by get_or_create_outline_geometry")
            .layout
            .clone();

        unsafe {
            if has_shadow {
                let sx = x + effects.shadow_offset_x as f32;
                let sy = y + effects.shadow_offset_y as f32;
                let shadow_brush = self.get_or_create_brush(target, effects.shadow_color)?;
                if outline_total > 0 {
                    self.stroke_fill_outline_at(slot, target, sx, sy, outline_total, &shadow_brush);
                }
                target.DrawTextLayout(
                    Vector2::new(sx, sy),
                    &text_layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if effects.outline2_size > 0 && outline_total > 0 {
                let brush = self.get_or_create_brush(target, effects.outline2_color)?;
                self.stroke_fill_outline_at(slot, target, x, y, outline_total, &brush);
            }

            if effects.outline1_size > 0 {
                let brush = self.get_or_create_brush(target, effects.outline1_color)?;
                self.stroke_fill_outline_at(slot, target, x, y, effects.outline1_size, &brush);
            }

            let text_brush = self.get_or_create_brush(target, style.color)?;
            target.DrawTextLayout(
                Vector2::new(x, y),
                &text_layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }

        Ok(())
    }

    fn stroke_fill_outline_at(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        x: f32,
        y: f32,
        thickness: i32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let Some(geometry) = self
            .text_cache[slot as usize]
            .as_ref()
            .and_then(|c| c.outline.as_ref())
            .cloned()
        else {
            debug_assert!(
                false,
                "stroke_fill_outline_at: outline geometry missing — \
                 caller must call get_or_create_outline_geometry first"
            );
            return;
        };
        unsafe {
            target.SetTransform(&Matrix3x2::translation(x, y));
            target.DrawGeometry(
                &geometry,
                brush,
                thickness as f32 * 2.0,
                self.stroke_style.as_ref(),
            );
            target.FillGeometry(&geometry, brush, None);
            target.SetTransform(&Matrix3x2::identity());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_outline_bitmap(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        key_ref: &OutlineBitmapKeyRef<'_>,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
    ) -> Result<(bool, IDWriteTextLayout)> {
        if let Some(c) = &self.outline_bitmap[slot as usize]
            && key_ref.matches(&c.key)
        {
            let layout = self.get_or_create_layout(
                slot,
                text,
                style,
                max_width,
                super::MEASURE_MAX_HEIGHT,
            )?;
            return Ok((true, layout));
        }
        let layout = self.get_or_create_layout(
            slot,
            text,
            style,
            max_width,
            super::MEASURE_MAX_HEIGHT,
        )?;
        let owned_key = key_ref.to_owned_reusing_layout(
            &self
                .text_cache[slot as usize]
                .as_ref()
                .expect("layout cache populated by get_or_create_layout")
                .key,
        );
        let bm = self.build_outline_bitmap(slot, target, style, owned_key, &layout)?;
        self.outline_bitmap[slot as usize] = Some(bm);
        Ok((false, layout))
    }

    fn build_outline_bitmap(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        style: &TextRenderStyle,
        key: OutlineBitmapKey,
        layout: &IDWriteTextLayout,
    ) -> Result<OutlineBitmap> {
        let text = key.text.as_ref();
        let max_width = f32::from_bits(key.max_width_bits);
        let max_height = f32::from_bits(key.max_height_bits);
        let effects = EffectiveOutlineStyle::from_style(style);
        let outline_total = effects.outline_total as f32;
        let shadow_dx = effects.shadow_offset_x as f32;
        let shadow_dy = effects.shadow_offset_y as f32;
        let mut tm = DWRITE_TEXT_METRICS::default();
        let overhang = unsafe {
            layout.GetMetrics(&mut tm)?;
            layout.GetOverhangMetrics()?
        };
        let bounds = compute_outline_bitmap_bounds(
            tm.width.max(tm.layoutWidth + overhang.right),
            tm.height.max(tm.layoutHeight + overhang.bottom).min(max_height),
            overhang,
            outline_total,
            shadow_dx,
            shadow_dy,
        );
        let bm_w = bounds.width;
        let bm_h = bounds.height;
        let pad_left = bounds.layout_origin_x;
        let pad_top = bounds.layout_origin_y;

        unsafe {
            let size = D2D_SIZE_F {
                width: bm_w,
                height: bm_h,
            };
            let bm_rt = target.CreateCompatibleRenderTarget(
                Some(&size),
                None,
                None,
                D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE,
            )?;
            let inner_rt: &ID2D1RenderTarget = &bm_rt;

            inner_rt.BeginDraw();
            let draw_result = (|| -> Result<()> {
                inner_rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                inner_rt.Clear(Some(&argb_to_color_f(0)));

                let origin_x = pad_left;
                let origin_y = pad_top;

                if effects.has_shadow {
                    let sx = origin_x + shadow_dx;
                    let sy = origin_y + shadow_dy;
                    let shadow_brush = inner_rt
                        .CreateSolidColorBrush(&argb_to_color_f(effects.shadow_color), None)?;

                    if outline_total > 0.0 {
                        self.draw_outline_only(
                            slot,
                            inner_rt,
                            text,
                            style,
                            max_width,
                            super::MEASURE_MAX_HEIGHT,
                            sx,
                            sy,
                            outline_total as i32,
                            &shadow_brush,
                        )?;
                    }
                    inner_rt.DrawTextLayout(
                        Vector2::new(sx, sy),
                        layout,
                        &shadow_brush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }

                if effects.outline2_size > 0 && outline_total > 0.0 {
                    let brush = inner_rt
                        .CreateSolidColorBrush(&argb_to_color_f(effects.outline2_color), None)?;
                    self.draw_outline_only(
                        slot,
                        inner_rt,
                        text,
                        style,
                        max_width,
                        super::MEASURE_MAX_HEIGHT,
                        origin_x,
                        origin_y,
                        outline_total as i32,
                        &brush,
                    )?;
                }

                if effects.outline1_size > 0 {
                    let brush = inner_rt
                        .CreateSolidColorBrush(&argb_to_color_f(effects.outline1_color), None)?;
                    self.draw_outline_only(
                        slot,
                        inner_rt,
                        text,
                        style,
                        max_width,
                        super::MEASURE_MAX_HEIGHT,
                        origin_x,
                        origin_y,
                        effects.outline1_size,
                        &brush,
                    )?;
                }
                Ok(())
            })();
            let end_result = inner_rt.EndDraw(None, None);
            draw_result?;
            end_result?;

            let bitmap: ID2D1Bitmap = bm_rt.GetBitmap()?;

            Ok(OutlineBitmap {
                key,
                bitmap,
                width: bm_w,
                height: bm_h,
                pad_left,
                pad_top,
            })
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_outline_only(
        &mut self,
        slot: MeasureSlot,
        target: &ID2D1RenderTarget,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
        x: f32,
        y: f32,
        thickness: i32,
        brush: &ID2D1SolidColorBrush,
    ) -> Result<()> {
        let path_geometry =
            self.get_or_create_outline_geometry(slot, text, style, max_width, max_height)?;
        unsafe {
            target.SetTransform(&Matrix3x2::translation(x, y));
            target.DrawGeometry(
                &path_geometry,
                brush,
                thickness as f32 * 2.0,
                self.stroke_style.as_ref(),
            );
            target.FillGeometry(&path_geometry, brush, None);
            target.SetTransform(&Matrix3x2::identity());
        }
        Ok(())
    }

    pub fn compute_text_line_rects(
        &mut self,
        slot: MeasureSlot,
        text: &str,
        style: &TextRenderStyle,
        bbox: TextBox,
        inflate: f32,
    ) -> Result<&[RECT]> {
        if text.is_empty() {
            self.hit_test_cache[slot as usize] = None;
            return Ok(&[]);
        }

        let TextBox {
            x: origin_x,
            y: origin_y,
            max_width,
            max_height: _,
        } = bbox;
        let key_ref = HitTestKeyRef::from_style(
            text,
            style,
            origin_x,
            origin_y,
            max_width,
            super::MEASURE_MAX_HEIGHT,
            inflate,
        );
        if self
            .hit_test_cache[slot as usize]
            .as_ref()
            .is_some_and(|cache| key_ref.matches(&cache.key))
        {
            return Ok(&self
                .hit_test_cache[slot as usize]
                .as_ref()
                .expect("hit-test cache checked above")
                .rects);
        }

        let layout = self.get_or_create_layout(
            slot,
            text,
            style,
            max_width,
            super::MEASURE_MAX_HEIGHT,
        )?;
        let text_len: u32 = text.encode_utf16().count() as u32;
        if text_len == 0 {
            self.hit_test_cache[slot as usize] = None;
            return Ok(&[]);
        }

        let metrics: Vec<DWRITE_HIT_TEST_METRICS> = unsafe {
            let mut needed: u32 = 0;
            let probe = layout.HitTestTextRange(0, text_len, 0.0, 0.0, None, &mut needed);
            if needed == 0 {
                return match probe {
                    Ok(()) => {
                        self.hit_test_cache[slot as usize] = None;
                        Ok(&[])
                    }
                    Err(e) => Err(e),
                };
            }
            let mut buf: Vec<DWRITE_HIT_TEST_METRICS> =
                vec![DWRITE_HIT_TEST_METRICS::default(); needed as usize];
            let mut actual: u32 = 0;
            layout.HitTestTextRange(0, text_len, 0.0, 0.0, Some(&mut buf), &mut actual)?;
            buf.truncate(actual as usize);
            buf
        };

        let inflate_i = inflate.ceil() as i32;
        let rects: Vec<RECT> = metrics
            .into_iter()
            .map(|m| {
                let left = (origin_x + m.left).floor() as i32 - inflate_i;
                let top = (origin_y + m.top).floor() as i32 - inflate_i;
                let right = (origin_x + m.left + m.width).ceil() as i32 + inflate_i;
                let bottom = (origin_y + m.top + m.height).ceil() as i32 + inflate_i;
                RECT {
                    left,
                    top,
                    right,
                    bottom,
                }
            })
            .collect();
        let key = key_ref.to_owned_reusing_layout(
            &self
                .text_cache[slot as usize]
                .as_ref()
                .expect("layout cache populated by get_or_create_layout")
                .key,
        );
        self.hit_test_cache[slot as usize] = Some(HitTestCache { key, rects });
        Ok(&self
            .hit_test_cache[slot as usize]
            .as_ref()
            .expect("hit-test cache stored above")
            .rects)
    }
}

#[cfg(test)]
#[path = "../../tests/unit/d2d/text.rs"]
mod tests;
