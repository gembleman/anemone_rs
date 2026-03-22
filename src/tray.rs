use std::mem::zeroed;
use std::ptr::{addr_of_mut, write_unaligned};

use crate::constants::WM_TRAY_ICON;
use crate::util::to_wide;
use windows::{
    Win32::{
        Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::Shell::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

pub struct TrayIcon {
    nid: NOTIFYICONDATAW,
    registered: bool,
}

impl TrayIcon {
    pub fn new() -> Self {
        Self {
            nid: unsafe { zeroed() },
            registered: false,
        }
    }

    pub fn create(&mut self, hwnd: HWND, icon_id: u32) -> Result<()> {
        unsafe {
            let hinstance = GetModuleHandleW(None)?;

            self.nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            self.nid.hWnd = hwnd;
            self.nid.uID = 1;
            self.nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            self.nid.uCallbackMessage = WM_TRAY_ICON;

            let icon = LoadIconW(Some(hinstance.into()), PCWSTR(icon_id as *const u16));
            self.nid.hIcon =
                icon.unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());

            let tip = "아네모네";
            let tip_wide = to_wide(tip);
            let sz_tip_ptr = addr_of_mut!(self.nid.szTip) as *mut u16;
            let sz_tip_len = 128;
            let copy_len = tip_wide.len().min(sz_tip_len);
            for i in 0..copy_len {
                write_unaligned(sz_tip_ptr.add(i), tip_wide[i]);
            }

            if !Shell_NotifyIconW(NIM_ADD, &self.nid).as_bool() {
                tracing::warn!("Shell_NotifyIconW(NIM_ADD) failed during create");
            }
            self.registered = true;

            Ok(())
        }
    }

    pub fn remove(&mut self) {
        if self.registered {
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.nid);
            }
            self.registered = false;
        }
    }

    pub fn restore(&mut self) {
        if self.registered {
            unsafe {
                if !Shell_NotifyIconW(NIM_ADD, &self.nid).as_bool() {
                    tracing::warn!("Shell_NotifyIconW(NIM_ADD) failed during restore");
                }
            }
        }
    }

    pub fn update_tooltip(&mut self, tip: &str) {
        unsafe {
            let tip_wide = to_wide(tip);
            let sz_tip_ptr = addr_of_mut!(self.nid.szTip) as *mut u16;
            let sz_tip_len = 128;
            let copy_len = tip_wide.len().min(sz_tip_len);
            for i in 0..copy_len {
                write_unaligned(sz_tip_ptr.add(i), tip_wide[i]);
            }
        }

        if self.registered {
            unsafe {
                if !Shell_NotifyIconW(NIM_MODIFY, &self.nid).as_bool() {
                    tracing::warn!("Shell_NotifyIconW(NIM_MODIFY) failed");
                }
            }
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
    }
}

pub fn register_taskbar_created_message() -> u32 {
    unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) }
}
