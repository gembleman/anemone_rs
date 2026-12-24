use windows_core::Error;
use windows_sys::Win32::{
    Foundation::{E_FAIL, HWND},
    UI::WindowsAndMessaging::{KillTimer, SetTimer},
};

use super::io_to_windows_error;
use crate::app::state::{self, OverlayNotice};
use crate::app::{App, MAGNETIC_NOTICE_DURATION_MS, MAGNETIC_NOTICE_TIMER};
use crate::dialogs::SettingsDialog;
use crate::magnetic::MagneticManager;
use crate::window;

type Result<T> = windows_core::Result<T>;

impl App {
    pub(super) fn set_magnetic_enabled(&mut self, enabled: bool) -> Result<()> {
        match state::magnetic_action(enabled, self.magnetic.is_some()) {
            state::MagneticAction::Noop => {}
            state::MagneticAction::Start => {
                let mut magnetic = MagneticManager::new(
                    self.hwnd,
                    self.model.config.effective().magnetic_minimize,
                    self.model.config.effective().window_visible,
                );
                if let Err(error) = magnetic.start() {
                    return Err(io_to_windows_error(error));
                }
                self.magnetic = Some(magnetic);
                if !self.show_overlay_notice(OverlayNotice::SelectMagneticTarget) {
                    if let Some(mut magnetic) = self.magnetic.take() {
                        magnetic.stop();
                    }
                    return Err(Error::new(
                        windows_core::HRESULT(E_FAIL),
                        "클립보드 감시를 일시 정지할 수 없습니다",
                    ));
                }
            }
            state::MagneticAction::Stop => {
                if let Some(mut magnetic) = self.magnetic.take() {
                    magnetic.stop();
                }
                self.clear_overlay_notice();
            }
        }
        Ok(())
    }

    pub(in crate::app) fn apply_magnetic_request(&mut self, enabled: bool) {
        if let Err(error) = self.set_magnetic_enabled(enabled) {
            tracing::error!("Failed to apply magnetic mode request: {error}");
        }
        self.reconcile_magnetic(enabled);
        self.refresh_settings_dialog();
        if !self
            .services
            .config_save
            .request(self.model.config.committed().clone())
        {
            tracing::error!("Failed to request magnetic mode persistence");
        }
    }

    pub(in crate::app) fn handle_magnetic_target_lost(&mut self, target: HWND) {
        if !self
            .magnetic
            .as_ref()
            .is_some_and(|magnetic| magnetic.lost_target(target))
        {
            return;
        }
        self.model
            .config
            .change(|_| false, |config, value| config.magnetic_mode = value);
        self.apply_magnetic_request(false);
    }

    pub(in crate::app) fn apply_window_visibility(&mut self) {
        let (minimize_with_target, configured) = {
            let config = self.model.config.effective();
            (config.magnetic_minimize, config.window_visible)
        };
        let hidden_with_target = self.magnetic.as_mut().is_some_and(|magnetic| {
            magnetic.update_policy(minimize_with_target, configured);
            magnetic.hides_main_window()
        });
        let notice_shown =
            self.model.runtime.overlay_notice.is_some() && self.model.runtime.notice_shows_window;
        window::set_window_visible(
            self.hwnd,
            (configured || notice_shown) && !hidden_with_target,
        );
    }

    pub(in crate::app) fn handle_magnetic_target_selected(&mut self, target: HWND) {
        if !self.model.config.effective().magnetic_mode {
            return;
        }
        let result = self
            .magnetic
            .as_mut()
            .ok_or_else(|| {
                Error::new(
                    windows_core::HRESULT(E_FAIL),
                    "자석 선택기가 실행 중이 아닙니다",
                )
            })
            .and_then(|magnetic| magnetic.attach(target).map_err(io_to_windows_error));
        if let Err(error) = result {
            tracing::error!("Failed to attach magnetic target: {error}");
            if let Some(mut magnetic) = self.magnetic.take() {
                magnetic.stop();
            }
            self.clear_overlay_notice();
        } else if !self.show_overlay_notice(OverlayNotice::MagneticTargetAttached) {
            if let Some(mut magnetic) = self.magnetic.take() {
                magnetic.stop();
            }
            self.clear_overlay_notice();
        }
        let committed_changed = self.reconcile_magnetic(true);
        self.refresh_settings_dialog();
        if committed_changed
            && !self
                .services
                .config_save
                .request(self.model.config.committed().clone())
        {
            tracing::error!("Failed to request selected magnetic target persistence");
        }
    }

    pub(in crate::app) fn handle_magnetic_notice_timer(&mut self) {
        self.clear_overlay_notice();
    }

    fn show_overlay_notice(&mut self, notice: OverlayNotice) -> bool {
        unsafe {
            let _ = KillTimer(self.hwnd, MAGNETIC_NOTICE_TIMER);
        }
        self.model.runtime.overlay_notice = Some(notice);
        self.model.runtime.notice_shows_window = true;
        self.apply_window_visibility();
        if !self.pause_clipboard_capture("자석 대상 선택") {
            self.model.runtime.overlay_notice = None;
            self.apply_window_visibility();
            return false;
        }
        if let Err(error) = self.paint() {
            tracing::warn!("Failed to paint magnetic notice: {error}");
        }
        if notice == OverlayNotice::MagneticTargetAttached {
            let timer = unsafe {
                SetTimer(
                    self.hwnd,
                    MAGNETIC_NOTICE_TIMER,
                    MAGNETIC_NOTICE_DURATION_MS,
                    None,
                )
            };
            if timer == 0 {
                tracing::warn!("Failed to start magnetic notice timer");
                self.clear_overlay_notice();
            }
        }
        true
    }

    fn clear_overlay_notice(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, MAGNETIC_NOTICE_TIMER);
        }
        if self.model.runtime.overlay_notice.take().is_none() {
            return;
        }
        self.apply_window_visibility();
        if let Err(error) = self.paint() {
            tracing::warn!("Failed to repaint after magnetic notice: {error}");
        }
        self.resume_clipboard_capture();
    }

    pub(super) fn reconcile_magnetic(&mut self, requested: bool) -> bool {
        self.model.config.reconcile(
            |config| &mut config.magnetic_mode,
            requested,
            self.magnetic.is_some(),
        )
    }

    pub(in crate::app) fn refresh_settings_dialog(&self) {
        if let Some(hwnd) = SettingsDialog::current_hwnd() {
            let config = self.model.config.effective().clone();
            SettingsDialog::refresh_external(hwnd, &config);
        }
    }
}
