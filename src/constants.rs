use windows::Win32::UI::WindowsAndMessaging::WM_USER;

pub const INITIAL_WINDOW_WIDTH: i32 = 400;
pub const INITIAL_WINDOW_HEIGHT: i32 = 200;
pub const INITIAL_WINDOW_X: i32 = 100;
pub const INITIAL_WINDOW_Y: i32 = 100;
pub const MIN_WINDOW_SIZE: i32 = 100;
pub const RESIZE_BORDER_WIDTH: i32 = 8;
pub const TRANSPARENT_ALPHA: u32 = 0x01000000;

pub const WM_TRAY_ICON: u32 = WM_USER + 1;

pub const WM_TRANSLATION_COMPLETE: u32 = WM_USER + 100;

pub const WM_DEFERRED_CLIPBOARD: u32 = WM_USER + 200;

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

pub const CB_ADDSTRING: u32 = 0x0143;
pub const CB_GETCURSEL: u32 = 0x0147;
pub const CB_SETCURSEL: u32 = 0x014E;
pub const CB_RESETCONTENT: u32 = 0x014B;
pub const CBN_SELCHANGE: u32 = 1;

pub const LB_ADDSTRING: u32 = 0x0180;
pub const LB_INSERTSTRING: u32 = 0x0181;
pub const LB_DELETESTRING: u32 = 0x0182;
pub const LB_SETCURSEL: u32 = 0x0186;
pub const LB_GETCURSEL: u32 = 0x0188;
pub const LB_GETTEXT: u32 = 0x0189;
pub const LB_GETTEXTLEN: u32 = 0x018A;
pub const LB_GETCOUNT: u32 = 0x018B;
pub const LB_ERR: i32 = -1;

pub const LBS_NOTIFY: u32 = 0x0001;
pub const LBS_NOINTEGRALHEIGHT: u32 = 0x0100;

pub const EM_REPLACESEL: u32 = 0x00C2;
pub const EM_SCROLLCARET: u32 = 0x00B7;
pub const EM_SETCHARFORMAT: u32 = WM_USER + 68;
pub const EM_SETBKGNDCOLOR: u32 = WM_USER + 67;

pub const CFM_BOLD: u32 = 0x00000001;
pub const CFM_COLOR: u32 = 0x40000000;
pub const CFM_SIZE: u32 = 0x80000000;

pub const CFE_BOLD: u32 = 0x00000001;

pub const SCF_SELECTION: u32 = 0x0001;

pub const TBM_GETPOS_VAL: u32 = 1024;

pub const SS_LEFT: u32 = 0x00000000;

pub const TCM_FIRST: u32 = 0x1300;
pub const TCM_INSERTITEMW: u32 = TCM_FIRST + 62;
pub const TCM_GETCURSEL: u32 = TCM_FIRST + 11;
pub const TCN_FIRST: i32 = -550;
pub const TCN_SELCHANGE: i32 = TCN_FIRST - 1;

pub const CF_UNICODETEXT: u32 = 13;

pub const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
pub const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
pub const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
pub const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
pub const WINEVENT_OUTOFCONTEXT: u32 = 0x0000;
pub const WINEVENT_SKIPOWNPROCESS: u32 = 0x0002;

pub const COLOR_RED_EDIT: u16 = 0x2C2;
pub const COLOR_GREEN_EDIT: u16 = 0x2C3;
pub const COLOR_BLUE_EDIT: u16 = 0x2C4;
