use std::cell::RefCell;
use std::rc::Rc;

use windows::{
    Win32::{
        Foundation::*,
        System::LibraryLoader::{GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        UI::Controls::RichEdit::{
            CFE_BOLD, CFE_ITALIC, CFM_BOLD, CFM_COLOR, CFM_FACE, CFM_ITALIC, CFM_SIZE,
            CHARFORMAT2W, EM_SETBKGNDCOLOR, EM_SETCHARFORMAT, SCF_SELECTION,
        },
        UI::Controls::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

use super::file_dialog::{FileFilter, save_file};
use super::font::{FontDialog, FontDialogConfig, FontStyle};
use super::helpers::{Dialog, DialogControls};
use crate::config::Config;
use crate::define_dialog_instance;
use crate::util::to_wide;

mod ctrl_id {
    pub const RICHEDIT: u16 = 3001;
    pub const CHK_LINEFEED: u16 = 3002;
    pub const RADIO_ORIGINAL: u16 = 3010;
    pub const RADIO_TRANSLATION: u16 = 3011;
    pub const RADIO_ALL: u16 = 3012;
    pub const BTN_CLEAR: u16 = 3020;
    pub const BTN_SAVE: u16 = 3021;
    pub const BTN_FONT: u16 = 3022;
}

const BACKLOG_WIDTH: i32 = 600;
const BACKLOG_HEIGHT: i32 = 500;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum BacklogFilter {
    Original,
    Translation,
    #[default]
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextKind {
    Name,
    Original,
    Translation,
}

#[derive(Debug, PartialEq, Eq)]
struct TextSegment {
    text: String,
    kind: TextKind,
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub name: Option<String>,
    pub original: String,
    pub translation: Option<String>,
}

impl LogEntry {
    pub fn new(original: String) -> Self {
        Self {
            name: None,
            original,
            translation: None,
        }
    }

    pub fn with_translation(mut self, translation: String) -> Self {
        self.translation = Some(translation);
        self
    }
}

#[derive(Default)]
pub struct BacklogStore {
    entries: Vec<LogEntry>,
}

impl BacklogStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&mut self, entry: LogEntry) {
        self.entries.push(entry);
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

fn format_entry(entry: &LogEntry, filter: BacklogFilter, add_linefeed: bool) -> Vec<TextSegment> {
    let mut segments = Vec::new();

    if let Some(name) = &entry.name
        && filter != BacklogFilter::Translation
    {
        segments.push(TextSegment {
            text: format!("[{name}] "),
            kind: TextKind::Name,
        });
    }
    if filter != BacklogFilter::Translation {
        segments.push(TextSegment {
            text: entry.original.clone(),
            kind: TextKind::Original,
        });
        if add_linefeed {
            segments.push(TextSegment {
                text: "\r\n".to_string(),
                kind: TextKind::Original,
            });
        }
    }
    if let Some(translation) = &entry.translation
        && filter != BacklogFilter::Original
    {
        segments.push(TextSegment {
            text: translation.clone(),
            kind: TextKind::Translation,
        });
        if add_linefeed {
            segments.push(TextSegment {
                text: "\r\n".to_string(),
                kind: TextKind::Translation,
            });
        }
    }
    if filter == BacklogFilter::All && add_linefeed {
        segments.push(TextSegment {
            text: "\r\n".to_string(),
            kind: TextKind::Original,
        });
    }

    segments
}

pub struct BacklogDialog {
    hwnd: HWND,
    richedit: HWND,
    group_filter: HWND,
    group_action: HWND,
    filter: BacklogFilter,
    add_linefeed: bool,
    store: Rc<RefCell<BacklogStore>>,
    font_face: Option<String>,
    font_point_size: i32,
    font_italic: bool,
}

impl DialogControls for BacklogDialog {
    fn dialog_hwnd(&self) -> HWND {
        self.hwnd
    }
}

thread_local! {
    static RICHEDIT_LOADED: RefCell<bool> = const { RefCell::new(false) };
}

define_dialog_instance!(BACKLOG_INSTANCE: BacklogDialog);

impl Dialog for BacklogDialog {
    type Params = (Rc<RefCell<Config>>, Rc<RefCell<BacklogStore>>);

    const CLASS_NAME: PCWSTR = w!("AnemoneBacklogClass");
    const TITLE: PCWSTR = w!("백로그");
    const WIDTH: i32 = BACKLOG_WIDTH;
    const HEIGHT: i32 = BACKLOG_HEIGHT;
    const EXTRA_STYLE: WINDOW_STYLE = WS_SIZEBOX;

    fn instance_slot() -> &'static std::thread::LocalKey<
        std::cell::RefCell<Option<std::rc::Rc<std::cell::RefCell<Self>>>>,
    > {
        &BACKLOG_INSTANCE
    }

    fn init(hwnd: HWND, _parent: HWND, (_config, store): Self::Params) -> Self {
        RICHEDIT_LOADED.with(|loaded| {
            if !*loaded.borrow() {
                let load_result = unsafe {
                    LoadLibraryExW(w!("Msftedit.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                };
                if let Err(e) = load_result {
                    tracing::error!("Failed to load Msftedit.dll: {e}");
                }
                *loaded.borrow_mut() = true;
            }
        });
        BacklogDialog {
            hwnd,
            richedit: HWND::default(),
            group_filter: HWND::default(),
            group_action: HWND::default(),
            filter: BacklogFilter::All,
            add_linefeed: true,
            store,
            font_face: None,
            font_point_size: 10,
            font_italic: false,
        }
    }

    fn create_controls(&mut self) -> Result<()> {
        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);

            self.richedit = CreateWindowExW(
                WS_EX_CLIENTEDGE,
                w!("RICHEDIT50W"),
                w!(""),
                WINDOW_STYLE(
                    WS_CHILD.0
                        | WS_VISIBLE.0
                        | WS_VSCROLL.0
                        | WS_HSCROLL.0
                        | ES_MULTILINE as u32
                        | ES_AUTOVSCROLL as u32
                        | ES_AUTOHSCROLL as u32
                        | ES_READONLY as u32,
                ),
                s(10),
                s(10),
                s(BACKLOG_WIDTH - 30),
                s(BACKLOG_HEIGHT - 120),
                Some(self.hwnd),
                Some(HMENU(ctrl_id::RICHEDIT as isize as *mut _)),
                Some(hinst.into()),
                None,
            )?;

            let _ = SendMessageW(
                self.richedit,
                EM_SETBKGNDCOLOR,
                Some(WPARAM(1)),
                Some(LPARAM(0)),
            );

            self.group_filter = self.create_group_box(10, BACKLOG_HEIGHT - 100, 350, 60, "필터")?;

            self.create_radio(
                20,
                BACKLOG_HEIGHT - 80,
                80,
                20,
                ctrl_id::RADIO_ORIGINAL,
                "원문만",
                self.filter == BacklogFilter::Original,
            )?;
            self.create_radio(
                105,
                BACKLOG_HEIGHT - 80,
                80,
                20,
                ctrl_id::RADIO_TRANSLATION,
                "번역만",
                self.filter == BacklogFilter::Translation,
            )?;
            self.create_radio(
                190,
                BACKLOG_HEIGHT - 80,
                60,
                20,
                ctrl_id::RADIO_ALL,
                "전체",
                self.filter == BacklogFilter::All,
            )?;

            self.create_checkbox(
                260,
                BACKLOG_HEIGHT - 80,
                90,
                20,
                ctrl_id::CHK_LINEFEED,
                "줄바꿈 추가",
                self.add_linefeed,
            )?;

            self.group_action =
                self.create_group_box(370, BACKLOG_HEIGHT - 100, 200, 60, "동작")?;

            self.create_button(
                380,
                BACKLOG_HEIGHT - 78,
                55,
                28,
                ctrl_id::BTN_CLEAR,
                "초기화",
            )?;
            self.create_button(445, BACKLOG_HEIGHT - 78, 55, 28, ctrl_id::BTN_SAVE, "저장")?;
            self.create_button(510, BACKLOG_HEIGHT - 78, 55, 28, ctrl_id::BTN_FONT, "폰트")?;

            self.refresh_richedit();
            Ok(())
        }
    }

    fn handle_message(&mut self, msg: u32, _wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        match msg {
            WM_SIZE => {
                let width = (lparam.0 & 0xFFFF) as i32;
                let height = ((lparam.0 >> 16) & 0xFFFF) as i32;
                self.on_size(width, height);
                Some(LRESULT(0))
            }
            _ => None,
        }
    }

    fn handle_command(&mut self, cmd: u16, _notify_code: u32) {
        use ctrl_id::*;

        match cmd {
            CHK_LINEFEED => {
                self.add_linefeed = !self.add_linefeed;
                self.refresh_richedit();
            }
            RADIO_ORIGINAL => {
                self.filter = BacklogFilter::Original;
                self.refresh_richedit();
            }
            RADIO_TRANSLATION => {
                self.filter = BacklogFilter::Translation;
                self.refresh_richedit();
            }
            RADIO_ALL => {
                self.filter = BacklogFilter::All;
                self.refresh_richedit();
            }
            BTN_CLEAR => self.clear_richedit(),
            BTN_SAVE => self.save_to_file(),
            BTN_FONT => self.choose_font(),
            _ => {}
        }
    }
}

impl BacklogDialog {
    fn append_entry_to_richedit(&self, entry: &LogEntry) {
        unsafe {
            let _ = SendMessageW(
                self.richedit,
                EM_SETSEL,
                Some(WPARAM(usize::MAX)),
                Some(LPARAM(-1)),
            );

            const COLOR_NAME: u32 = 0x00A00000;
            const COLOR_ORIGINAL: u32 = 0x00000000;
            const COLOR_TRANSLATE: u32 = 0x00008000;

            for segment in format_entry(entry, self.filter, self.add_linefeed) {
                let (color, bold) = match segment.kind {
                    TextKind::Name => (COLOR_NAME, true),
                    TextKind::Original => (COLOR_ORIGINAL, false),
                    TextKind::Translation => (COLOR_TRANSLATE, false),
                };
                self.append_styled_text(&segment.text, color, bold);
            }

            let _ = SendMessageW(
                self.richedit,
                EM_SCROLLCARET,
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
        }
    }

    unsafe fn append_styled_text(&self, text: &str, color: u32, bold: bool) {
        unsafe {
            let mut cf = CHARFORMAT2W::default();
            cf.Base.cbSize = std::mem::size_of::<CHARFORMAT2W>() as u32;
            cf.Base.dwMask = CFM_COLOR | CFM_SIZE | CFM_BOLD | CFM_ITALIC;
            cf.Base.crTextColor = COLORREF(color);
            cf.Base.yHeight = self.font_point_size.max(1) * 20;

            if bold {
                cf.Base.dwEffects |= CFE_BOLD;
            }
            if self.font_italic {
                cf.Base.dwEffects |= CFE_ITALIC;
            }

            if let Some(ref face) = self.font_face {
                cf.Base.dwMask |= CFM_FACE;
                let face_utf16: Vec<u16> = face.encode_utf16().collect();
                let copy_len = face_utf16.len().min(cf.Base.szFaceName.len() - 1);
                cf.Base.szFaceName[..copy_len].copy_from_slice(&face_utf16[..copy_len]);
            }

            let _ = SendMessageW(
                self.richedit,
                EM_SETCHARFORMAT,
                Some(WPARAM(SCF_SELECTION as usize)),
                Some(LPARAM(&cf as *const _ as isize)),
            );

            let wide = to_wide(text);
            let _ = SendMessageW(
                self.richedit,
                EM_REPLACESEL,
                Some(WPARAM(0)),
                Some(LPARAM(wide.as_ptr() as isize)),
            );
        }
    }

    fn clear_richedit(&mut self) {
        self.store.borrow_mut().clear();
        unsafe {
            let _ = SetWindowTextW(self.richedit, w!(""));
        }
    }

    fn refresh_richedit(&self) {
        unsafe {
            let _ = SetWindowTextW(self.richedit, w!(""));
        }
        for entry in &self.store.borrow().entries {
            self.append_entry_to_richedit(entry);
        }
    }

    fn choose_font(&mut self) {
        let cfg = FontDialogConfig {
            initial_face: self.font_face.clone(),
            initial_style: FontStyle {
                bold: false,
                italic: self.font_italic,
            },
            initial_point_size: self.font_point_size,
            no_activate: false,
        };

        let Some(result) = FontDialog::show(self.hwnd, cfg) else {
            return;
        };

        self.font_face = Some(result.face_name);
        self.font_italic = result.style.italic;
        if result.point_size > 0 {
            self.font_point_size = result.point_size;
        }
        self.refresh_richedit();
    }

    fn save_to_file(&self) {
        use std::io::Write;

        let filters = [
            FileFilter {
                name: "텍스트 파일 (*.txt)",
                spec: "*.txt",
            },
            FileFilter {
                name: "모든 파일 (*.*)",
                spec: "*.*",
            },
        ];
        let Some(path) = save_file(self.hwnd, "백로그 저장", &filters, Some("txt"), None)
        else {
            return;
        };

        let mut content = String::new();
        for entry in &self.store.borrow().entries {
            if let Some(ref name) = entry.name {
                content.push_str(&format!("[{}] ", name));
            }
            content.push_str(&entry.original);
            content.push_str("\r\n");
            if let Some(ref trans) = entry.translation {
                content.push_str(trans);
                content.push_str("\r\n");
            }
            content.push_str("\r\n");
        }

        match std::fs::File::create(&path) {
            Ok(mut file) => {
                if let Err(e) = file
                    .write_all(&[0xEF, 0xBB, 0xBF])
                    .and_then(|_| file.write_all(content.as_bytes()))
                {
                    tracing::error!("backlog save write failed: {e}");
                }
            }
            Err(e) => {
                tracing::error!("backlog save file create failed: {e}");
            }
        }
    }

    fn on_size(&self, width: i32, height: i32) {
        unsafe {
            let dpi = crate::dpi::dpi_for_window(self.hwnd);
            let s = |v: i32| crate::dpi::scale(v, dpi);

            let _ = SetWindowPos(
                self.richedit,
                None,
                s(10),
                s(10),
                width - s(30),
                height - s(120),
                SWP_NOZORDER,
            );

            let dy = height - s(BACKLOG_HEIGHT);
            let move_to = |ctrl: HWND, x: i32, y: i32, w: i32, h: i32| {
                let _ = SetWindowPos(ctrl, None, s(x), s(y) + dy, s(w), s(h), SWP_NOZORDER);
            };
            let move_ctrl = |id: u16, x: i32, y: i32, w: i32, h: i32| {
                if let Ok(ctrl) = GetDlgItem(Some(self.hwnd), id as i32) {
                    move_to(ctrl, x, y, w, h);
                }
            };

            move_to(self.group_filter, 10, BACKLOG_HEIGHT - 100, 350, 60);
            move_to(self.group_action, 370, BACKLOG_HEIGHT - 100, 200, 60);

            use ctrl_id::*;
            move_ctrl(RADIO_ORIGINAL, 20, BACKLOG_HEIGHT - 80, 80, 20);
            move_ctrl(RADIO_TRANSLATION, 105, BACKLOG_HEIGHT - 80, 80, 20);
            move_ctrl(RADIO_ALL, 190, BACKLOG_HEIGHT - 80, 60, 20);
            move_ctrl(CHK_LINEFEED, 260, BACKLOG_HEIGHT - 80, 90, 20);
            move_ctrl(BTN_CLEAR, 380, BACKLOG_HEIGHT - 78, 55, 28);
            move_ctrl(BTN_SAVE, 445, BACKLOG_HEIGHT - 78, 55, 28);
            move_ctrl(BTN_FONT, 510, BACKLOG_HEIGHT - 78, 55, 28);
        }
    }
}

pub fn add_to_backlog(store: &Rc<RefCell<BacklogStore>>, entry: LogEntry) {
    store.borrow_mut().push(entry);
    BACKLOG_INSTANCE.with(|cell| {
        let Ok(guard) = cell.try_borrow() else {
            return;
        };
        if let Some(ref dialog) = *guard
            && let Ok(d) = dialog.try_borrow()
            && let Some(entry) = store.borrow().entries.last()
        {
            d.append_entry_to_richedit(entry);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{BacklogFilter, BacklogStore, LogEntry, TextKind, format_entry};

    fn sample_entry() -> LogEntry {
        LogEntry {
            name: Some("화자".to_string()),
            original: "원문".to_string(),
            translation: Some("번역".to_string()),
        }
    }

    fn combined_text(filter: BacklogFilter, add_linefeed: bool) -> String {
        format_entry(&sample_entry(), filter, add_linefeed)
            .into_iter()
            .map(|segment| segment.text)
            .collect()
    }

    #[test]
    fn formats_each_backlog_filter() {
        assert_eq!(
            combined_text(BacklogFilter::All, true),
            "[화자] 원문\r\n번역\r\n\r\n"
        );
        assert_eq!(combined_text(BacklogFilter::Original, false), "[화자] 원문");
        assert_eq!(combined_text(BacklogFilter::Translation, true), "번역\r\n");
    }

    #[test]
    fn preserves_text_roles_for_styled_rendering() {
        let segments = format_entry(&sample_entry(), BacklogFilter::All, false);
        assert_eq!(segments[0].kind, TextKind::Name);
        assert_eq!(segments[1].kind, TextKind::Original);
        assert_eq!(segments[2].kind, TextKind::Translation);
    }

    #[test]
    fn store_keeps_entries_without_a_dialog() {
        let mut store = BacklogStore::new();
        store.push(sample_entry());

        assert_eq!(store.entries.len(), 1);
        assert_eq!(store.entries[0].original, "원문");
    }
}
