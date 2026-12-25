use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::backlog::BacklogStore;
use super::config_state::ConfigState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ClientSize {
    pub width: i32,
    pub height: i32,
}

impl ClientSize {
    pub(super) const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    pub(super) fn drawable(width: i32, height: i32) -> Option<Self> {
        (width > 0 && height > 0).then_some(Self { width, height })
    }
}

#[derive(Debug)]
pub(super) struct PendingTranslation {
    pub req_id: u64,
    pub original: Arc<str>,
    pub cache_key: crate::translation::CacheKey,
    requested_at: Instant,
}

impl PendingTranslation {
    pub(super) fn new(
        req_id: u64,
        original: impl Into<Arc<str>>,
        cache_key: crate::translation::CacheKey,
    ) -> Self {
        Self {
            req_id,
            original: original.into(),
            cache_key,
            requested_at: Instant::now(),
        }
    }

    pub(super) fn age(&self) -> Duration {
        self.requested_at.elapsed()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct QueuedHookText {
    pub text: String,
    pub full_string: bool,
}

pub(super) const MAX_QUEUED_HOOK_TEXTS: usize = 8;

const HOOK_PENDING_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn waits_for_pending_translation(pending_age: Option<Duration>) -> bool {
    matches!(pending_age, Some(age) if age < HOOK_PENDING_TIMEOUT)
}

#[derive(Debug)]
pub(super) struct TranslationCompletion<T, E> {
    pub original: Arc<str>,
    pub cache_key: crate::translation::CacheKey,
    pub result: Result<T, E>,
}

pub(super) fn correlate_translation<T, E>(
    pending: &mut Option<PendingTranslation>,
    req_id: u64,
    result: Result<T, E>,
) -> Option<TranslationCompletion<T, E>> {
    if pending.as_ref().map(|request| request.req_id) != Some(req_id) {
        return None;
    }

    let request = pending.take()?;
    Some(TranslationCompletion {
        original: request.original,
        cache_key: request.cache_key,
        result,
    })
}

pub(super) const fn should_watch_clipboard(
    configured: bool,
    translate_dialog_active: bool,
) -> bool {
    configured && !translate_dialog_active
}

pub(super) const fn clipboard_capture_is_paused(
    translation_dialog: bool,
    file_translation_dialog: bool,
    settings_dialog: bool,
    context_menu: bool,
    overlay_notice: bool,
    hook_session: bool,
) -> bool {
    translation_dialog
        || file_translation_dialog
        || settings_dialog
        || context_menu
        || overlay_notice
        || hook_session
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MagneticAction {
    Noop,
    Start,
    Stop,
}

pub(super) const fn magnetic_action(enabled: bool, active: bool) -> MagneticAction {
    match (enabled, active) {
        (true, false) => MagneticAction::Start,
        (false, true) => MagneticAction::Stop,
        _ => MagneticAction::Noop,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppCommand {
    WindowShow,
    ClickThrough,
    ClipboardWatch,
    BackgroundToggle,
    BorderToggle,
    MagneticMode,
    Settings,
    Translate,
    Backlog,
    FileTrans,
    TextSizeUp,
    TextSizeDown,
    HistoryPrev,
    HistoryNext,
    HookFind,
    HookStop,
    Exit,
}

pub(super) struct AppState {
    pub client_size: ClientSize,
    pub resizing: bool,
    pub pending_resize: Option<ClientSize>,
    pub original_text: String,
    pub translated_text: String,
    pub overlay_notice: Option<OverlayNotice>,
    pub notice_shows_window: bool,
    pub pending_translation: Option<PendingTranslation>,
    pub clipboard_debounce: ClipboardDebounce,
    pub hook_session: Option<HookSessionInfo>,
    pub hook_merger: crate::hook::text_bridge::TextMerger,
    pub hook_text_queue: VecDeque<QueuedHookText>,
    pub overlay_view: OverlayView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum OverlayView {
    #[default]
    Live,
    History {
        steps_back_from_newest: usize,
    },
}

impl OverlayView {
    pub(super) fn step_back(self, backlog_len: usize, live_shows_newest_entry: bool) -> Self {
        let Some(oldest) = backlog_len.checked_sub(1) else {
            return self;
        };
        let steps_back_from_newest = match self {
            Self::Live if live_shows_newest_entry => 1,
            Self::Live => 0,
            Self::History {
                steps_back_from_newest,
            } => steps_back_from_newest + 1,
        };
        Self::History {
            steps_back_from_newest: steps_back_from_newest.min(oldest),
        }
    }

    pub(super) fn step_forward(self, live_shows_newest_entry: bool) -> Self {
        let Self::History {
            steps_back_from_newest,
        } = self
        else {
            return Self::Live;
        };
        let newest_visible_step = usize::from(live_shows_newest_entry);
        match steps_back_from_newest.checked_sub(1) {
            Some(next) if next >= newest_visible_step => Self::History {
                steps_back_from_newest: next,
            },
            _ => Self::Live,
        }
    }

    pub(super) fn keep_anchored_after_push(self, backlog_len: usize) -> Self {
        let Self::History {
            steps_back_from_newest,
        } = self
        else {
            return self;
        };
        Self::History {
            steps_back_from_newest: (steps_back_from_newest + 1).min(backlog_len.saturating_sub(1)),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct HookSessionInfo {
    pub pid: u32,
    pub process_name: String,
    pub exe_sha256: Option<String>,
    pub arch_label: String,
    pub detected_engines: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OverlayNotice {
    SelectMagneticTarget,
    MagneticTargetAttached,
}

impl OverlayNotice {
    pub(super) const fn text(self) -> &'static str {
        match self {
            Self::SelectMagneticTarget => "따라다닐 창을 선택해주세요.",
            Self::MagneticTargetAttached => "해당 창을 따라다닐게요! >.<",
        }
    }
}

pub(super) struct AppModel {
    pub config: ConfigState,
    pub backlog: BacklogStore,
    pub runtime: AppState,
}

#[derive(Clone)]
pub(super) enum AppAction {
    Command(AppCommand),
    PreviewSettings(u64),
    SettingsApplied,
    ClearBacklog,
    ClearTranslationCache,
    SetTranslationRoute {
        route: crate::config::TranslationRoute,
        config: crate::config::TranslationRouteConfig,
    },
    SaveHookProfile {
        hook_name: String,
        hook_code: Option<String>,
    },
    SetHookMergeWindow(u32),
    HotkeyCaptureStarted,
    HotkeyCaptureEnded,
    SettingsDialogClosed(u64),
    TranslateDialogClosed(u64),
    FileTransDialogClosed(u64),
    UpdateCheckSettled(Option<i64>),
    UpdateButtonPressed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    Repaint,
    SyncWindowState,
    SaveConfig,
    RefreshSettings,
    SetWindowVisible(bool),
    SetClickThrough(bool),
    SetClipboardWatch(bool),
    SetMagnetic(bool),
    ReregisterHotkeys,
    SuspendHotkeys,
    ResumeHotkeys,
    ClearTranslationCache,
    OpenDialog(DialogKind),
    SettingsDialogClosed,
    TranslateDialogClosed(u64),
    FileTransDialogClosed(u64),
    Close,
    CheckOrApplyUpdate,
    HookStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DialogKind {
    Settings,
    Translate,
    Backlog,
    FileTranslation,
    HookFind,
}

pub(super) const TRANSLATING_TEXT: &str = "[번역 중...]";

impl AppModel {
    pub(super) fn discard_pending_translation(&mut self) -> bool {
        if self.runtime.pending_translation.take().is_none()
            || self.runtime.translated_text != TRANSLATING_TEXT
        {
            return false;
        }
        self.runtime.translated_text.clear();
        true
    }

    pub(super) fn update(&mut self, action: AppAction) -> Vec<Effect> {
        match action {
            AppAction::Command(command) => self.update_command(command),
            AppAction::PreviewSettings(session) => {
                if !self.config.is_current(session) {
                    return Vec::new();
                }
                vec![Effect::SyncWindowState, Effect::Repaint]
            }
            AppAction::SettingsApplied => {
                vec![
                    Effect::SyncWindowState,
                    Effect::Repaint,
                    Effect::SaveConfig,
                    Effect::ReregisterHotkeys,
                ]
            }
            AppAction::ClearBacklog => {
                self.backlog.clear();
                self.runtime.overlay_view = OverlayView::Live;
                vec![Effect::Repaint]
            }
            AppAction::ClearTranslationCache => vec![Effect::ClearTranslationCache],
            AppAction::SetTranslationRoute { route, config } => {
                let mut translation = self.config.effective().translation.clone();
                if !translation.set_route_config(route, config.clone()) {
                    return Vec::new();
                }
                self.config.change(
                    |_| config,
                    |target, selection| {
                        target.translation.set_route_config(route, selection);
                    },
                );
                vec![Effect::SaveConfig]
            }
            AppAction::SaveHookProfile {
                hook_name,
                hook_code,
            } => {
                let Some(session) = self.runtime.hook_session.as_ref() else {
                    return Vec::new();
                };
                let profile = crate::config::SavedHookProfile {
                    process_name: session.process_name.clone(),
                    exe_sha256: session.exe_sha256.clone(),
                    hook_name,
                    hook_code,
                };
                self.config.change(
                    |config| {
                        let mut hook = config.hook.clone();
                        hook.save_profile(profile);
                        hook
                    },
                    |target, hook| target.hook = hook,
                );
                vec![Effect::SaveConfig]
            }
            AppAction::SetHookMergeWindow(window_ms) => {
                let window_ms = window_ms.clamp(
                    crate::config::MIN_MERGE_WINDOW_MS,
                    crate::config::MAX_MERGE_WINDOW_MS,
                );
                if self.config.effective().hook.merge_window_ms == window_ms {
                    return Vec::new();
                }
                self.config.change(
                    |_| window_ms,
                    |target, value| target.hook.merge_window_ms = value,
                );
                self.runtime.hook_merger.set_window_ms(u64::from(window_ms));
                vec![Effect::SaveConfig]
            }
            AppAction::HotkeyCaptureStarted => vec![Effect::SuspendHotkeys],
            AppAction::HotkeyCaptureEnded => vec![Effect::ResumeHotkeys],
            AppAction::SettingsDialogClosed(session) => {
                if !self.config.end_session(session) {
                    return Vec::new();
                }
                vec![
                    Effect::SettingsDialogClosed,
                    Effect::SyncWindowState,
                    Effect::Repaint,
                ]
            }
            AppAction::TranslateDialogClosed(session) => {
                vec![Effect::TranslateDialogClosed(session)]
            }
            AppAction::FileTransDialogClosed(session) => {
                vec![Effect::FileTransDialogClosed(session)]
            }
            AppAction::UpdateCheckSettled(new_last_check) => {
                let Some(timestamp) = new_last_check else {
                    return Vec::new();
                };
                self.config.change(
                    |_| timestamp,
                    |target, value| target.last_update_check = value,
                );
                vec![Effect::SaveConfig]
            }
            AppAction::UpdateButtonPressed => vec![Effect::CheckOrApplyUpdate],
        }
    }

    fn update_command(&mut self, command: AppCommand) -> Vec<Effect> {
        match command {
            AppCommand::WindowShow => {
                let visible = self.config.change(
                    |config| !config.window_visible,
                    |target, value| target.window_visible = value,
                );
                vec![Effect::SetWindowVisible(visible)]
            }
            AppCommand::ClickThrough => {
                let enabled = self.config.change(
                    |config| !config.click_through,
                    |target, value| target.click_through = value,
                );
                vec![Effect::SetClickThrough(enabled), Effect::RefreshSettings]
            }
            AppCommand::ClipboardWatch if self.runtime.hook_session.is_some() => Vec::new(),
            AppCommand::ClipboardWatch => {
                let enabled = self.config.change(
                    |config| !config.clipboard_watch,
                    |target, value| target.clipboard_watch = value,
                );
                vec![Effect::SetClipboardWatch(enabled)]
            }
            AppCommand::BackgroundToggle => {
                self.config.change(
                    |config| !config.background_visible,
                    |target, value| target.background_visible = value,
                );
                vec![Effect::Repaint, Effect::RefreshSettings]
            }
            AppCommand::BorderToggle => {
                self.config.change(
                    |config| !config.border_visible,
                    |target, value| target.border_visible = value,
                );
                vec![Effect::Repaint, Effect::RefreshSettings]
            }
            AppCommand::MagneticMode => {
                let enabled = self.config.change(
                    |config| !config.magnetic_mode,
                    |target, value| target.magnetic_mode = value,
                );
                vec![Effect::SetMagnetic(enabled)]
            }
            AppCommand::Settings => vec![Effect::OpenDialog(DialogKind::Settings)],
            AppCommand::Translate => vec![Effect::OpenDialog(DialogKind::Translate)],
            AppCommand::Backlog => vec![Effect::OpenDialog(DialogKind::Backlog)],
            AppCommand::FileTrans => vec![Effect::OpenDialog(DialogKind::FileTranslation)],
            AppCommand::HookFind => vec![Effect::OpenDialog(DialogKind::HookFind)],
            AppCommand::HookStop => vec![Effect::HookStop],
            AppCommand::TextSizeUp => {
                self.change_all_text_sizes(|size| (size + 1).min(100));
                vec![Effect::Repaint, Effect::RefreshSettings]
            }
            AppCommand::TextSizeDown => {
                self.change_all_text_sizes(|size| (size - 1).max(6));
                vec![Effect::Repaint, Effect::RefreshSettings]
            }
            AppCommand::HistoryPrev => {
                let view = self
                    .runtime
                    .overlay_view
                    .step_back(self.backlog.len(), self.live_shows_newest_entry());
                self.set_overlay_view(view)
            }
            AppCommand::HistoryNext => {
                let view = self
                    .runtime
                    .overlay_view
                    .step_forward(self.live_shows_newest_entry());
                self.set_overlay_view(view)
            }
            AppCommand::Exit => vec![Effect::Close],
        }
    }

    fn live_shows_newest_entry(&self) -> bool {
        self.runtime.pending_translation.is_none() && !self.backlog.is_empty()
    }

    fn set_overlay_view(&mut self, view: OverlayView) -> Vec<Effect> {
        if self.runtime.overlay_view == view {
            return Vec::new();
        }
        self.runtime.overlay_view = view;
        vec![Effect::Repaint]
    }

    pub(super) fn display_text(&self) -> (&str, &str) {
        let OverlayView::History {
            steps_back_from_newest,
        } = self.runtime.overlay_view
        else {
            return (&self.runtime.original_text, &self.runtime.translated_text);
        };
        match self.backlog.entry_from_back(steps_back_from_newest) {
            Some(entry) => (
                entry.original.as_str(),
                entry.translation.as_deref().unwrap_or(""),
            ),
            None => (&self.runtime.original_text, &self.runtime.translated_text),
        }
    }

    fn change_all_text_sizes(&mut self, next: impl FnOnce(i32) -> i32) {
        self.config.change(
            |config| next(config.translation_style.size),
            |target, size| {
                target.translation_style.size = size;
                target.name_style.size = size;
                target.original_style.size = size;
            },
        );
    }
}

#[derive(Debug, Default)]
pub(super) struct ClipboardDebounce {
    pending: Option<String>,
}

impl ClipboardDebounce {
    pub(super) fn submit(&mut self, text: String) {
        self.pending = Some(text);
    }

    pub(super) fn take(&mut self) -> Option<String> {
        self.pending.take()
    }

    pub(super) fn clear(&mut self) {
        self.pending = None;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/app/state.rs"]
mod tests;
