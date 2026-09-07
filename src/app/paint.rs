use windows_sys::Win32::{Graphics::Gdi::InvalidateRect, UI::WindowsAndMessaging::SetTimer};

use windows_core::Result;

use super::rendering::{
    RenderBlock, build_notice_render_blocks, build_render_blocks, composition_retry_delay_ms,
    dip_rect_to_pixels, pixels_to_dips,
};
use super::{App, COMPOSITION_RETRY_TIMER, FRAME_RETRY_TIMER, state};
use crate::d2d::MeasureSlot;
use crate::d2d::{CompositionRenderer, WaitOutcome};

struct FramePlan {
    render_blocks: Vec<RenderBlock>,
    margin_x: i32,
    dpi: u32,
    client_width: f32,
    client_height: f32,
    max_width: f32,
    background_visible: bool,
    background_color: u32,
    border_visible: bool,
    border_width: i32,
    border_color: u32,
}

impl App {
    const FRAME_RETRY_DELAY_MS: u32 = 16;

    fn text_layout_extent(size: f32, margin: i32) -> f32 {
        (size - margin.saturating_mul(2) as f32).max(1.0)
    }

    fn ensure_composition_ready(&mut self) -> Result<bool> {
        if self.composition.is_some() {
            return Ok(true);
        }
        if self.composition_retry_scheduled {
            return Ok(false);
        }
        let Some(d2d_renderer) = self.d2d_renderer.as_ref() else {
            tracing::warn!("paint: d2d_renderer 미초기화 — 합성 렌더러 부착 보류");
            return Ok(false);
        };
        match CompositionRenderer::new(
            windows::Win32::Foundation::HWND(self.hwnd),
            d2d_renderer.factory(),
        ) {
            Ok(c) => {
                tracing::info!("DComp composition renderer initialized");
                self.composition = Some(c);
                self.composition_init_failures = 0;
                Ok(true)
            }
            Err(e) => {
                let delay_ms = composition_retry_delay_ms(self.composition_init_failures);
                self.composition_init_failures = self.composition_init_failures.saturating_add(1);
                let timer = unsafe { SetTimer(self.hwnd, COMPOSITION_RETRY_TIMER, delay_ms, None) };
                self.composition_retry_scheduled = timer != 0;
                tracing::error!("CompositionRenderer init failed: {e}; retry in {delay_ms} ms");
                Ok(false)
            }
        }
    }

    fn build_frame_plan(&mut self) -> Option<FramePlan> {
        let cfg = &self.model.config;

        let background_visible = cfg.background_visible;
        let background_color = cfg.background_color;
        let border_visible = cfg.border_visible;
        let border_width = cfg.border_width;
        let border_color = cfg.border_color;
        let margin_x = cfg.text_margin_x;

        let mut render_blocks = match self.model.runtime.overlay_notice {
            Some(notice) => build_notice_render_blocks(cfg, notice.text()),
            None => {
                let (original, translated) = self.model.display_text();
                build_render_blocks(&self.model.config, original, translated)
            }
        };

        let composition = self.composition.as_ref()?;
        let dpi = crate::dpi::dpi_for_window(self.hwnd).max(1);
        let dpi_changed = composition.set_dpi(dpi as f32);
        let renderer = self.d2d_renderer.as_mut()?;
        if dpi_changed {
            renderer.invalidate_device_caches();
        }
        let client_width = pixels_to_dips(self.model.runtime.client_size.width, dpi);
        let client_height = pixels_to_dips(self.model.runtime.client_size.height, dpi);
        let max_width = Self::text_layout_extent(client_width, margin_x);
        if let Some(first) = render_blocks.first() {
            let mut top = first.top;
            for block in &mut render_blocks {
                block.top = top;
                match renderer.measure_text_height(block.slot, &block.text, &block.style, max_width)
                {
                    Ok(height) => block.height = height,
                    Err(error) => {
                        tracing::warn!("DirectWrite text measurement failed: {error}");
                    }
                }
                top += block.height + block.gap_after;
            }
        }

        if cfg.hook.debug_log && self.model.runtime.hook_session.is_some() {
            let blocks = render_blocks
                .iter()
                .map(|block| {
                    format!(
                        "slot={:?} top={:.1} height={:.1} text={:?}",
                        block.slot, block.top, block.height, block.text
                    )
                })
                .collect::<Vec<_>>()
                .join(" | ");
            let diagnostic = format!(
                "client_px={}x{} client_dip={:.1}x{:.1} dpi={} max_width={:.1} blocks=[{}]",
                self.model.runtime.client_size.width,
                self.model.runtime.client_size.height,
                client_width,
                client_height,
                dpi,
                max_width,
                blocks
            );
            if self.last_render_diagnostic.as_deref() != Some(&diagnostic) {
                tracing::info!(
                    target: crate::logging::LUNAHOOK_TARGET,
                    "[overlay-layout]{diagnostic}"
                );
                self.last_render_diagnostic = Some(diagnostic);
            }
        }

        Some(FramePlan {
            render_blocks,
            margin_x,
            dpi,
            client_width,
            client_height,
            max_width,
            background_visible,
            background_color,
            border_visible,
            border_width,
            border_color,
        })
    }

    fn update_hit_region(&mut self, plan: &FramePlan) {
        self.hit_region.clear();
        self.full_hit_region = plan.background_visible || plan.border_visible;
        if !self.full_hit_region
            && !plan.render_blocks.is_empty()
            && let Some(d2d) = self.d2d_renderer.as_mut()
        {
            for block in &plan.render_blocks {
                let shadow_inflate = if block.style.shadow_enabled {
                    block
                        .style
                        .shadow_offset_x
                        .saturating_abs()
                        .saturating_add(block.style.shadow_offset_y.saturating_abs())
                } else {
                    0
                };
                let inflate = block
                    .style
                    .outline1_size
                    .saturating_add(block.style.outline2_size)
                    .saturating_add(shadow_inflate)
                    .saturating_add(1) as f32;
                match d2d.compute_text_line_rects(
                    block.slot,
                    &block.text,
                    &block.style,
                    crate::d2d::TextBox {
                        x: plan.margin_x as f32,
                        y: block.top,
                        max_width: plan.max_width,
                        max_height: plan.client_height,
                    },
                    inflate,
                ) {
                    Ok(rects) => self
                        .hit_region
                        .extend(rects.iter().map(|rect| dip_rect_to_pixels(rect, plan.dpi))),
                    Err(e) => tracing::warn!("compute_text_line_rects failed: {e}"),
                }
            }
        }
    }

    fn prune_render_slots(&mut self, render_blocks: &[RenderBlock]) {
        let mut used_slots = [true; MeasureSlot::COUNT];
        if self.model.runtime.overlay_notice.is_none() {
            used_slots = [false; MeasureSlot::COUNT];
            for block in render_blocks {
                used_slots[block.slot as usize] = true;
            }
        }
        if let Some(renderer) = self.d2d_renderer.as_mut() {
            renderer.prune_unused_slots(used_slots);
        }
    }

    pub(super) fn paint(&mut self) -> Result<()> {
        #[cfg(feature = "benchmark")]
        use super::bench::{PhaseField, phase_now, phase_record};

        #[cfg(feature = "benchmark")]
        let t = phase_now();

        if self.frame_retry_scheduled || !self.ensure_composition_ready()? {
            return Ok(());
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::LazyInit, t);

        let Some(plan) = self.build_frame_plan() else {
            return Ok(());
        };
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Setup, t);

        let Some(composition) = self.composition.as_ref() else {
            return Ok(());
        };
        let Some(renderer) = self.d2d_renderer.as_mut() else {
            return Ok(());
        };

        match composition.wait_for_back_buffer(0) {
            WaitOutcome::Ready => {}
            WaitOutcome::Timeout => {
                if !self.frame_retry_scheduled {
                    let timer = unsafe {
                        SetTimer(
                            self.hwnd,
                            FRAME_RETRY_TIMER,
                            Self::FRAME_RETRY_DELAY_MS,
                            None,
                        )
                    };
                    self.frame_retry_scheduled = timer != 0;
                    if timer == 0 {
                        tracing::warn!("DComp frame retry timer could not be created");
                        unsafe {
                            let _ = InvalidateRect(self.hwnd, std::ptr::null(), 0);
                        }
                    }
                }
                return Ok(());
            }
            WaitOutcome::Failed(e) => {
                tracing::error!("DComp back buffer wait failed: {e}; recreating stack");
                self.recover_render_stack();
                return Ok(());
            }
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::SwapChainWait, t);

        let ctx = composition.begin_draw();

        renderer.configure_frame(ctx);

        let clear_color = if plan.background_visible {
            plan.background_color
        } else {
            0
        };
        renderer.clear(ctx, clear_color);
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::BeginClear, t);

        let mut frame_error = false;

        if plan.border_visible
            && let Err(e) = renderer.draw_border(
                ctx,
                plan.client_width,
                plan.client_height,
                plan.border_width,
                plan.border_color,
            )
        {
            tracing::error!("D2D draw_border failed: {e}");
            frame_error = true;
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Border, t);

        for block in &plan.render_blocks {
            if let Err(e) = renderer.draw_text(
                ctx,
                block.slot,
                &block.text,
                crate::d2d::TextBox {
                    x: plan.margin_x as f32,
                    y: block.top,
                    max_width: plan.max_width,
                    max_height: plan.client_height,
                },
                &block.style,
            ) {
                tracing::error!("D2D draw_text failed: {e}");
                frame_error = true;
            }
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Text, t);

        if let Err(e) = composition.end_draw() {
            tracing::warn!("DComp end_draw failed ({e}); recreating stack");
            self.recover_render_stack();
            return Ok(());
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::EndDraw, t);

        if frame_error {
            tracing::warn!("D2D frame contained draw errors; recreating stack");
            self.recover_render_stack();
            return Ok(());
        }

        if let Err(e) = composition.present(0) {
            tracing::warn!("DComp present failed ({e}); recreating stack");
            self.recover_render_stack();
            return Ok(());
        }
        #[cfg(feature = "benchmark")]
        let t = phase_record(PhaseField::Present, t);

        self.update_hit_region(&plan);
        #[cfg(feature = "benchmark")]
        let _ = phase_record(PhaseField::HitRegion, t);

        self.prune_render_slots(&plan.render_blocks);

        Ok(())
    }

    fn handle_device_lost(&mut self) {
        self.composition = None;
        if let Some(d2d) = self.d2d_renderer.as_mut() {
            d2d.invalidate_device_caches();
        }
    }

    fn recover_render_stack(&mut self) {
        self.handle_device_lost();
        unsafe {
            let _ = InvalidateRect(self.hwnd, std::ptr::null(), 0);
        }
    }

    pub(super) fn resize(&mut self, width: i32, height: i32) -> Result<()> {
        let Some(size) = state::ClientSize::drawable(width, height) else {
            return Ok(());
        };

        if self.model.runtime.client_size == size {
            return Ok(());
        }

        if self.model.runtime.resizing {
            self.model.runtime.pending_resize = Some(size);
            return Ok(());
        }

        self.model.runtime.client_size = size;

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
