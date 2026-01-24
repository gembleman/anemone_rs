use std::mem::zeroed;

use windows::Win32::{
    Foundation::*, Graphics::Gdi::*, UI::Controls::Dialogs::*, UI::WindowsAndMessaging::*,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FontStyle {
    pub bold: bool,
    pub italic: bool,
}

impl FontStyle {
    pub fn from_bits(bits: u8) -> Self {
        Self {
            bold: bits & 1 != 0,
            italic: bits & 2 != 0,
        }
    }

    pub fn to_bits(&self) -> u8 {
        let mut bits = 0u8;
        if self.bold {
            bits |= 1;
        }
        if self.italic {
            bits |= 2;
        }
        bits
    }
}

#[derive(Debug, Clone)]
pub struct FontResult {
    pub face_name: String,
    pub style: FontStyle,
    pub height: i32,
    pub point_size: i32,
}

impl FontResult {
    pub fn from_logfont(lf: &LOGFONTW, point_size: i32) -> Self {
        let face_name = String::from_utf16_lossy(
            &lf.lfFaceName[..lf
                .lfFaceName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(lf.lfFaceName.len())],
        );

        Self {
            face_name,
            style: FontStyle {
                bold: lf.lfWeight >= 700,
                italic: lf.lfItalic != 0,
            },
            height: lf.lfHeight,
            point_size,
        }
    }

    #[allow(dead_code)]
    pub fn to_logfont(&self, hdc: HDC) -> LOGFONTW {
        let mut lf: LOGFONTW = unsafe { zeroed() };

        let face_utf16: Vec<u16> = self.face_name.encode_utf16().collect();
        let copy_len = face_utf16.len().min(lf.lfFaceName.len() - 1);
        lf.lfFaceName[..copy_len].copy_from_slice(&face_utf16[..copy_len]);

        lf.lfWeight = if self.style.bold { 700 } else { 400 };
        lf.lfItalic = if self.style.italic { 1 } else { 0 };

        lf.lfHeight = unsafe {
            let dpi = GetDeviceCaps(Some(hdc), LOGPIXELSY);
            -((self.point_size * dpi) / 72)
        };

        lf
    }
}

#[derive(Default)]
pub struct FontDialogConfig {
    pub initial_face: Option<String>,
    pub initial_style: FontStyle,
    pub initial_point_size: i32,
    pub no_activate: bool,
}

pub struct FontDialog;

impl FontDialog {
    pub fn show(hwnd: HWND, config: FontDialogConfig) -> Option<FontResult> {
        unsafe { Self::show_impl(hwnd, config) }
    }

    #[allow(dead_code)]
    pub fn show_simple(hwnd: HWND) -> Option<FontResult> {
        Self::show(hwnd, FontDialogConfig::default())
    }

    unsafe fn show_impl(hwnd: HWND, config: FontDialogConfig) -> Option<FontResult> {
        unsafe {
            let mut lf: LOGFONTW = zeroed();

            if let Some(ref face) = config.initial_face {
                let face_utf16: Vec<u16> = face.encode_utf16().collect();
                let copy_len = face_utf16.len().min(lf.lfFaceName.len() - 1);
                lf.lfFaceName[..copy_len].copy_from_slice(&face_utf16[..copy_len]);
            }

            lf.lfWeight = if config.initial_style.bold { 700 } else { 400 };
            lf.lfItalic = if config.initial_style.italic { 1 } else { 0 };

            let hdc = GetDC(Some(hwnd));
            if config.initial_point_size > 0 {
                let dpi = GetDeviceCaps(Some(hdc), LOGPIXELSY);
                lf.lfHeight = -((config.initial_point_size * dpi) / 72);
            } else {
                lf.lfHeight = -16;
            }
            ReleaseDC(Some(hwnd), hdc);

            let mut cf: CHOOSEFONTW = zeroed();
            cf.lStructSize = std::mem::size_of::<CHOOSEFONTW>() as u32;
            cf.hwndOwner = hwnd;
            cf.lpLogFont = &mut lf;
            cf.iPointSize = config.initial_point_size.max(10) * 10;

            cf.Flags = CF_SCREENFONTS | CF_NOVERTFONTS | CF_INITTOLOGFONTSTRUCT | CF_NOSCRIPTSEL;

            if config.no_activate {
                let mut flags = cf.Flags;
                flags |= CF_ENABLEHOOK;
                cf.Flags = flags;
                cf.lpfnHook = Some(Self::hook_proc_noactivate);
            }

            cf.rgbColors = COLORREF(0);
            cf.nFontType = SCREEN_FONTTYPE;

            if ChooseFontW(&mut cf).as_bool() {
                Some(FontResult::from_logfont(&lf, cf.iPointSize / 10))
            } else {
                None
            }
        }
    }

    unsafe extern "system" fn hook_proc_noactivate(
        hdlg: HWND,
        msg: u32,
        _wparam: WPARAM,
        lparam: LPARAM,
    ) -> usize {
        unsafe {
            match msg {
                WM_INITDIALOG => {
                    let ex_style = GetWindowLongW(hdlg, GWL_EXSTYLE);
                    SetWindowLongW(hdlg, GWL_EXSTYLE, ex_style | WS_EX_NOACTIVATE.0 as i32);
                    return 1;
                }

                WM_MOVING | WM_SIZING => {
                    let prc = lparam.0 as *mut RECT;
                    if !prc.is_null() {
                        let rc = &*prc;
                        let _ = SetWindowPos(
                            hdlg,
                            None,
                            rc.left,
                            rc.top,
                            rc.right - rc.left,
                            rc.bottom - rc.top,
                            SWP_NOZORDER,
                        );
                    }
                }

                _ => {}
            }

            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_font_style_bits() {
        let style = FontStyle::from_bits(3);
        assert!(style.bold);
        assert!(style.italic);
        assert_eq!(style.to_bits(), 3);

        let style2 = FontStyle::from_bits(1);
        assert!(style2.bold);
        assert!(!style2.italic);
    }
}
