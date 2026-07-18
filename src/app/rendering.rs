use std::sync::Arc;

use windows::{
    Win32::{
        Foundation::D2DERR_RECREATE_TARGET,
        Graphics::Dxgi::{DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET},
    },
    core::{Error, Result},
};

use super::{App, state};
use crate::d2d::CompositionRenderer;
use crate::window::TextRenderStyle;

impl App {
    fn text_layout_extent(size: i32, margin: i32) -> f32 {
        size.saturating_sub(margin.saturating_mul(2)).max(1) as f32
    }

    pub(super) fn paint(&mut self) -> Result<()> {
        #[cfg(feature = "benchmark")]
        use super::bench::{PhaseField, phase_now, phase_record};

        #[cfg(feature = "benchmark")]
        let t = phase_now();
        if self.composition.is_none() {
            let Some(d2d_renderer) = self.d2d_renderer.as_ref() else {
                tracing::warn!("paint: d2d_renderer 미초기화 — 합성 렌더러 부착 보류");
                return Ok(());
            };
            match CompositionRenderer::new(self.hwnd, d2d_renderer.factory()) {
                Ok(c) => {
                    tracing::info!("DComp composition renderer initialized");
                    self.composition = Some(c);
                }
                Err(e) => {
                    tracing::error!("CompositionRenderer init failed: {e}");
                    return Ok(());
                }
            }
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::LazyInit, t);

        let cfg = self.config.borrow();

        let background_visible = cfg.background_visible;
        let background_color = cfg.background_color;
        let border_visible = cfg.border_visible;
        let border_width = cfg.border_width;
        let border_color = cfg.border_color;

        let text_style = &cfg.translation_style;
        let render_style = TextRenderStyle {
            font_size: text_style.size,
            font_face: Arc::from(text_style.font_face.as_str()),
            font_style: text_style.font_style,
            color: text_style.color_primary,
            outline1_size: text_style.outline1_size,
            outline1_color: text_style.color_outline1,
            outline2_size: text_style.outline2_size,
            outline2_color: text_style.color_outline2,
            shadow_enabled: text_style.shadow_enabled,
            shadow_color: text_style.color_shadow,
            shadow_offset_x: cfg.shadow_offset_x,
            shadow_offset_y: cfg.shadow_offset_y,
        };
        let margin_x = cfg.text_margin_x;
        let margin_y = cfg.text_margin_y;

        drop(cfg);

        let composition = match self.composition.as_ref() {
            Some(c) => c,
            None => return Ok(()),
        };
        let renderer = match self.d2d_renderer.as_mut() {
            Some(r) => r,
            None => return Ok(()),
        };
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Setup, t);

        if !composition.wait_for_back_buffer(1000) {
            tracing::warn!("DComp wait_for_back_buffer timed out or failed; skipping paint");
            return Ok(());
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::SwapChainWait, t);

        let ctx = composition.begin_draw();

        renderer.configure_frame(ctx);

        let clear_color = if background_visible {
            background_color
        } else {
            0
        };
        renderer.clear(ctx, clear_color);
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::BeginClear, t);

        if border_visible
            && let Err(e) = renderer.draw_border(
                ctx,
                self.state.client_size.width,
                self.state.client_size.height,
                border_width,
                border_color,
            )
        {
            tracing::error!("D2D draw_border failed: {e}");
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Border, t);

        if !self.state.current_text.is_empty() {
            let max_width = Self::text_layout_extent(self.state.client_size.width, margin_x);
            let max_height = Self::text_layout_extent(self.state.client_size.height, margin_y);
            if let Err(e) = renderer.draw_text(
                ctx,
                &self.state.current_text,
                crate::d2d::TextBox {
                    x: margin_x as f32,
                    y: margin_y as f32,
                    max_width,
                    max_height,
                },
                &render_style,
            ) {
                tracing::error!("D2D draw_text failed: {e}");
            }
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Text, t);

        if let Err(e) = composition.end_draw() {
            if Self::is_device_lost(&e) {
                tracing::warn!("DComp end_draw: device lost ({e}), recreating stack");
                self.handle_device_lost();
                return Ok(());
            }
            tracing::error!("DComp end_draw failed: {e}");
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::EndDraw, t);

        if let Err(e) = composition.present(0) {
            if Self::is_device_lost(&e) {
                tracing::warn!("DComp present: device lost ({e}), recreating stack");
                self.handle_device_lost();
                return Ok(());
            }
            tracing::error!("DComp present failed: {e}");
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Present, t);

        self.hit_region.clear();
        if !background_visible && !self.state.current_text.is_empty() {
            let max_width = Self::text_layout_extent(self.state.client_size.width, margin_x);
            let max_height = Self::text_layout_extent(self.state.client_size.height, margin_y);
            let shadow_inflate = if render_style.shadow_enabled {
                render_style
                    .shadow_offset_x
                    .saturating_abs()
                    .saturating_add(render_style.shadow_offset_y.saturating_abs())
            } else {
                0
            };
            let inflate =
                (render_style.outline1_size + render_style.outline2_size + shadow_inflate + 1)
                    as f32;
            if let Some(d2d) = self.d2d_renderer.as_mut() {
                match d2d.compute_text_line_rects(
                    &self.state.current_text,
                    &render_style,
                    crate::d2d::TextBox {
                        x: margin_x as f32,
                        y: margin_y as f32,
                        max_width,
                        max_height,
                    },
                    inflate,
                ) {
                    Ok(rects) => self.hit_region = rects,
                    Err(e) => tracing::warn!("compute_text_line_rects failed: {e}"),
                }
            }
        }
        #[cfg(feature = "benchmark")]
        let _ = phase_record(PhaseField::HitRegion, t);

        Ok(())
    }

    fn is_device_lost(e: &Error) -> bool {
        let code = e.code();
        code == D2DERR_RECREATE_TARGET
            || code == DXGI_ERROR_DEVICE_REMOVED
            || code == DXGI_ERROR_DEVICE_RESET
    }

    fn handle_device_lost(&mut self) {
        self.composition = None;
        if let Some(d2d) = self.d2d_renderer.as_mut() {
            d2d.invalidate_device_caches();
        }
    }

    pub(super) fn resize(&mut self, width: i32, height: i32) -> Result<()> {
        let Some(size) = state::ClientSize::drawable(width, height) else {
            return Ok(());
        };

        self.state.client_size = size;

        let resize_failed = if let Some(composition) = self.composition.as_mut() {
            match composition.resize(width as u32, height as u32) {
                Ok(()) => false,
                Err(e) => {
                    tracing::error!("CompositionRenderer.resize failed: {e}");
                    true
                }
            }
        } else {
            false
        };
        if resize_failed {
            self.handle_device_lost();
        }

        self.paint()
    }
}
