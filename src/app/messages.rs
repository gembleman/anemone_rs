use windows_sys::Win32::UI::WindowsAndMessaging::{WM_APP, WM_USER};

pub(crate) const WM_TRAY_ICON: u32 = WM_USER + 1;
pub(crate) const WM_TRANSLATION_COMPLETE: u32 = WM_USER + 100;
pub(crate) const WM_APP_REFRESH: u32 = WM_APP + 1;
pub(crate) const WM_DEFERRED_RESIZE: u32 = WM_APP + 3;
pub(crate) const WM_DEFERRED_PAINT: u32 = WM_APP + 4;
pub(crate) const WM_APP_ACTION: u32 = WM_APP + 5;
pub(crate) const WM_APP_MAGNETIC_TARGET_SELECTED: u32 = WM_APP + 6;
pub(crate) const WM_APP_MAGNETIC_REPOSITION: u32 = WM_APP + 8;
pub(crate) const WM_APP_DRAIN_DEFERRED: u32 = WM_APP + 9;
pub(crate) const WM_APP_FILE_TRANSLATION_ENDED: u32 = WM_APP + 10;
pub(crate) const WM_APP_MAGNETIC_TARGET_LOST: u32 = WM_APP + 11;
pub(crate) const WM_UPDATE_RESULT: u32 = WM_APP + 40;
pub(crate) const WM_UPDATE_PROGRESS: u32 = WM_APP + 41;
pub(crate) const WM_APP_HOOK_STATE: u32 = WM_APP + 7;
