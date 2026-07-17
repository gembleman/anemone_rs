use crate::window::TextRenderStyle;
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
    cache::{OutlineBitmap, OutlineBitmapKey, OutlineBitmapKeyRef},
    color::argb_to_color_f,
    renderer::D2DRenderer,
};

impl D2DRenderer {
    pub fn draw_text(
        &mut self,
        target: &ID2D1RenderTarget,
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
        let outline_total = style.outline1_size + style.outline2_size;
        let has_shadow =
            style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0);
        let has_outline = outline_total > 0;

        if !has_outline && !has_shadow {
            let text_layout = self.get_or_create_layout(text, style, max_width, max_height)?;
            unsafe {
                let text_brush = self.get_or_create_brush(target, style.color)?;
                target.DrawTextLayout(
                    Vector2::new(x, y),
                    &text_layout,
                    &text_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
            return Ok(());
        }

        let key_ref = OutlineBitmapKeyRef::from_style(text, style, max_width, max_height);

        if self.miss_tracker.is_overloaded() {
            self.outline_bitmap = None;
            let hit = self
                .miss_tracker
                .last_key
                .as_ref()
                .is_some_and(|k| key_ref.matches(k));
            if !hit {
                self.miss_tracker.last_key = Some(key_ref.to_owned());
            }
            self.miss_tracker.record(!hit);
            return self.draw_text_direct(target, text, bbox, style);
        }

        let (hit, text_layout) =
            self.ensure_outline_bitmap(target, &key_ref, text, style, max_width, max_height)?;
        self.miss_tracker.record(!hit);
        let need_update_last = self
            .miss_tracker
            .last_key
            .as_ref()
            .is_none_or(|k| !key_ref.matches(k));
        if need_update_last {
            self.miss_tracker.last_key = Some(key_ref.to_owned());
        }

        unsafe {
            if let Some(bm) = &self.outline_bitmap {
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
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        Ok(())
    }

    fn draw_text_direct(
        &mut self,
        target: &ID2D1RenderTarget,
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
        let outline_total = (style.outline1_size + style.outline2_size).max(0);
        let has_shadow =
            style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0);

        let _ = self.get_or_create_outline_geometry(text, style, max_width, max_height)?;
        let text_layout = self.get_or_create_layout(text, style, max_width, max_height)?;

        unsafe {
            if has_shadow {
                let sx = x + style.shadow_offset_x as f32;
                let sy = y + style.shadow_offset_y as f32;
                let shadow_brush = self.get_or_create_brush(target, style.shadow_color)?;
                if outline_total > 0 {
                    self.stroke_fill_outline_at(target, sx, sy, outline_total, &shadow_brush);
                }
                target.DrawTextLayout(
                    Vector2::new(sx, sy),
                    &text_layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if style.outline2_size > 0 && outline_total > 0 {
                let brush = self.get_or_create_brush(target, style.outline2_color)?;
                self.stroke_fill_outline_at(target, x, y, outline_total, &brush);
            }

            if style.outline1_size > 0 {
                let brush = self.get_or_create_brush(target, style.outline1_color)?;
                self.stroke_fill_outline_at(target, x, y, style.outline1_size, &brush);
            }

            let text_brush = self.get_or_create_brush(target, style.color)?;
            target.DrawTextLayout(
                Vector2::new(x, y),
                &text_layout,
                &text_brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }

        Ok(())
    }

    fn stroke_fill_outline_at(
        &mut self,
        target: &ID2D1RenderTarget,
        x: f32,
        y: f32,
        thickness: i32,
        brush: &ID2D1SolidColorBrush,
    ) {
        let Some(geometry) = self
            .text_cache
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

    fn ensure_outline_bitmap(
        &mut self,
        target: &ID2D1RenderTarget,
        key_ref: &OutlineBitmapKeyRef<'_>,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
    ) -> Result<(bool, IDWriteTextLayout)> {
        if let Some(c) = &self.outline_bitmap
            && key_ref.matches(&c.key)
        {
            let layout = self.get_or_create_layout(text, style, max_width, max_height)?;
            return Ok((true, layout));
        }
        let owned_key = key_ref.to_owned();
        let (bm, layout) =
            self.build_outline_bitmap(target, text, style, max_width, max_height, owned_key)?;
        self.outline_bitmap = Some(bm);
        Ok((false, layout))
    }

    fn build_outline_bitmap(
        &mut self,
        target: &ID2D1RenderTarget,
        text: &str,
        style: &TextRenderStyle,
        max_width: f32,
        max_height: f32,
        key: OutlineBitmapKey,
    ) -> Result<(OutlineBitmap, IDWriteTextLayout)> {
        let outline_total = (style.outline1_size + style.outline2_size).max(0) as f32;
        let (shadow_dx, shadow_dy) =
            if style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0) {
                (style.shadow_offset_x as f32, style.shadow_offset_y as f32)
            } else {
                (0.0, 0.0)
            };
        let pad_left = outline_total + (-shadow_dx).max(0.0);
        let pad_top = outline_total + (-shadow_dy).max(0.0);
        let pad_right = outline_total + shadow_dx.max(0.0);
        let pad_bot = outline_total + shadow_dy.max(0.0);

        let layout = self.get_or_create_layout(text, style, max_width, max_height)?;
        let mut tm = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.GetMetrics(&mut tm)?;
        }
        let text_w = tm.widthIncludingTrailingWhitespace.max(0.0);
        let text_h = tm.height.max(0.0);

        let bm_w = (pad_left + text_w + pad_right).ceil().max(1.0);
        let bm_h = (pad_top + text_h + pad_bot).ceil().max(1.0);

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
            inner_rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            inner_rt.Clear(Some(&argb_to_color_f(0)));

            let origin_x = pad_left;
            let origin_y = pad_top;

            if style.shadow_enabled && (style.shadow_offset_x != 0 || style.shadow_offset_y != 0) {
                let sx = origin_x + shadow_dx;
                let sy = origin_y + shadow_dy;
                let shadow_brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(style.shadow_color), None)?;

                if outline_total > 0.0 {
                    self.draw_outline_only(
                        inner_rt,
                        text,
                        style,
                        max_width,
                        max_height,
                        sx,
                        sy,
                        outline_total as i32,
                        &shadow_brush,
                    )?;
                }
                inner_rt.DrawTextLayout(
                    Vector2::new(sx, sy),
                    &layout,
                    &shadow_brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }

            if style.outline2_size > 0 && outline_total > 0.0 {
                let brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(style.outline2_color), None)?;
                self.draw_outline_only(
                    inner_rt,
                    text,
                    style,
                    max_width,
                    max_height,
                    origin_x,
                    origin_y,
                    outline_total as i32,
                    &brush,
                )?;
            }

            if style.outline1_size > 0 {
                let brush =
                    inner_rt.CreateSolidColorBrush(&argb_to_color_f(style.outline1_color), None)?;
                self.draw_outline_only(
                    inner_rt,
                    text,
                    style,
                    max_width,
                    max_height,
                    origin_x,
                    origin_y,
                    style.outline1_size,
                    &brush,
                )?;
            }

            inner_rt.EndDraw(None, None)?;

            let bitmap: ID2D1Bitmap = bm_rt.GetBitmap()?;

            Ok((
                OutlineBitmap {
                    key,
                    bitmap,
                    width: bm_w,
                    height: bm_h,
                    pad_left,
                    pad_top,
                },
                layout,
            ))
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_outline_only(
        &mut self,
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
            self.get_or_create_outline_geometry(text, style, max_width, max_height)?;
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
        text: &str,
        style: &TextRenderStyle,
        bbox: TextBox,
        inflate: f32,
    ) -> Result<Vec<RECT>> {
        if text.is_empty() {
            return Ok(Vec::new());
        }

        let TextBox {
            x: origin_x,
            y: origin_y,
            max_width,
            max_height,
        } = bbox;
        let layout = self.get_or_create_layout(text, style, max_width, max_height)?;
        let text_len: u32 = text.encode_utf16().count() as u32;
        if text_len == 0 {
            return Ok(Vec::new());
        }

        let metrics: Vec<DWRITE_HIT_TEST_METRICS> = unsafe {
            let mut needed: u32 = 0;
            let probe = layout.HitTestTextRange(0, text_len, 0.0, 0.0, None, &mut needed);
            if needed == 0 {
                return match probe {
                    Ok(()) => Ok(Vec::new()),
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
        let rects = metrics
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
        Ok(rects)
    }
}
