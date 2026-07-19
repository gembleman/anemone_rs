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

pub const WM_APP_REFRESH: u32 = WM_APP + 1;

pub const WM_APP_SET_MAGNETIC: u32 = WM_APP + 2;

pub const WM_DEFERRED_RESIZE: u32 = WM_APP + 3;
pub const WM_DEFERRED_PAINT: u32 = WM_APP + 4;

pub const WM_APP_ACTION: u32 = WM_APP + 5;

pub const WM_APP_MAGNETIC_TARGET_SELECTED: u32 = WM_APP + 6;

pub const MAX_RESPONSE_STORAGE: usize = 100;

pub const TBM_GETPOS_VAL: u32 = 1024;

pub const COLOR_RED_EDIT: u16 = 0x2C2;
pub const COLOR_GREEN_EDIT: u16 = 0x2C3;
pub const COLOR_BLUE_EDIT: u16 = 0x2C4;
