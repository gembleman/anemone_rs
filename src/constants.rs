use windows::Win32::UI::WindowsAndMessaging::{WM_APP, WM_USER};

pub const APP_ICON_ID: u32 = 1;
pub const INITIAL_WINDOW_WIDTH: i32 = 400;
pub const INITIAL_WINDOW_HEIGHT: i32 = 200;
pub const INITIAL_WINDOW_X: i32 = 100;
pub const INITIAL_WINDOW_Y: i32 = 100;
pub const MIN_WINDOW_SIZE: i32 = 100;
pub const RESIZE_BORDER_WIDTH: i32 = 8;

pub const WM_TRAY_ICON: u32 = WM_USER + 1;

pub const WM_TRANSLATION_COMPLETE: u32 = WM_USER + 100;

pub const WM_DEFERRED_CLIPBOARD: u32 = WM_USER + 200;

pub const WM_APP_REFRESH: u32 = WM_APP + 1;

pub const WM_PROGRESS_TOTAL_SIZE: u32 = WM_USER + 300;
pub const WM_PROGRESS_TOTAL_COUNT: u32 = WM_USER + 301;
pub const WM_PROGRESS_INDEX: u32 = WM_USER + 302;
pub const WM_PROGRESS_NAME: u32 = WM_USER + 303;
pub const WM_PROGRESS_LIST_SIZE: u32 = WM_USER + 304;
pub const WM_PROGRESS_UPDATE: u32 = WM_USER + 305;
pub const WM_PROGRESS_CURRENT: u32 = WM_USER + 306;
pub const WM_PROGRESS_COMPLETE: u32 = WM_USER + 307;
pub const WM_PROGRESS_ERROR: u32 = WM_USER + 308;

pub const MAX_RESPONSE_STORAGE: usize = 100;

pub const TBM_GETPOS_VAL: u32 = 1024;

pub const COLOR_RED_EDIT: u16 = 0x2C2;
pub const COLOR_GREEN_EDIT: u16 = 0x2C3;
pub const COLOR_BLUE_EDIT: u16 = 0x2C4;
