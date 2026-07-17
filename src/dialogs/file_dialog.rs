use std::path::PathBuf;

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST,
    FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileOpenDialog, IFileSaveDialog, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HRESULT, PCWSTR, Result};

use crate::util::to_wide;

pub struct FileFilter<'a> {
    pub name: &'a str,
    pub spec: &'a str,
}

struct FilterStorage {
    _wide: Vec<Vec<u16>>,
    specs: Vec<COMDLG_FILTERSPEC>,
}

fn build_filters(filters: &[FileFilter]) -> FilterStorage {
    let mut wide: Vec<Vec<u16>> = Vec::with_capacity(filters.len() * 2);
    let mut specs: Vec<COMDLG_FILTERSPEC> = Vec::with_capacity(filters.len());

    for f in filters {
        let name_w = to_wide(f.name);
        let spec_w = to_wide(f.spec);
        let name_ptr = PCWSTR(name_w.as_ptr());
        let spec_ptr = PCWSTR(spec_w.as_ptr());
        wide.push(name_w);
        wide.push(spec_w);
        specs.push(COMDLG_FILTERSPEC {
            pszName: name_ptr,
            pszSpec: spec_ptr,
        });
    }

    FilterStorage { _wide: wide, specs }
}

unsafe fn shell_item_to_path(item: &IShellItem) -> Result<PathBuf> {
    unsafe {
        let path_ptr = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = path_ptr.to_string().map(PathBuf::from);
        CoTaskMemFree(Some(path_ptr.0 as *const _));
        Ok(path?)
    }
}

fn show_was_accepted(result: Result<()>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(false),
        Err(error) => Err(error),
    }
}

pub fn open_file(hwnd: HWND, title: &str, filters: &[FileFilter]) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;

        if !title.is_empty() {
            let title_w = to_wide(title);
            dialog.SetTitle(PCWSTR(title_w.as_ptr()))?;
        }

        let storage = build_filters(filters);
        if !storage.specs.is_empty() {
            dialog.SetFileTypes(&storage.specs)?;
        }

        dialog.SetOptions(FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST)?;

        if !show_was_accepted(dialog.Show(Some(hwnd)))? {
            return Ok(None);
        }

        let item: IShellItem = dialog.GetResult()?;
        shell_item_to_path(&item).map(Some)
    }
}

pub fn open_files_multi(
    hwnd: HWND,
    title: &str,
    filters: &[FileFilter],
) -> Result<Option<Vec<PathBuf>>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;

        if !title.is_empty() {
            let title_w = to_wide(title);
            dialog.SetTitle(PCWSTR(title_w.as_ptr()))?;
        }

        let storage = build_filters(filters);
        if !storage.specs.is_empty() {
            dialog.SetFileTypes(&storage.specs)?;
        }

        dialog.SetOptions(FOS_PATHMUSTEXIST | FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT)?;

        if !show_was_accepted(dialog.Show(Some(hwnd)))? {
            return Ok(None);
        }

        let items = dialog.GetResults()?;

        let count = items.GetCount()?;
        let mut paths = Vec::with_capacity(count as usize);
        for i in 0..count {
            paths.push(shell_item_to_path(&items.GetItemAt(i)?)?);
        }
        Ok(Some(paths))
    }
}

pub fn pick_folder(hwnd: HWND, title: &str) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_ALL)?;

        dialog.SetOptions(FOS_PICKFOLDERS)?;

        if !title.is_empty() {
            let title_w = to_wide(title);
            dialog.SetTitle(PCWSTR(title_w.as_ptr()))?;
        }

        if !show_was_accepted(dialog.Show(Some(hwnd)))? {
            return Ok(None);
        }

        let item: IShellItem = dialog.GetResult()?;
        shell_item_to_path(&item).map(Some)
    }
}

pub fn save_file(
    hwnd: HWND,
    title: &str,
    filters: &[FileFilter],
    default_ext: Option<&str>,
    initial: Option<&std::path::Path>,
) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_ALL)?;

        if !title.is_empty() {
            let title_w = to_wide(title);
            dialog.SetTitle(PCWSTR(title_w.as_ptr()))?;
        }

        let storage = build_filters(filters);
        if !storage.specs.is_empty() {
            dialog.SetFileTypes(&storage.specs)?;
        }

        if let Some(ext) = default_ext {
            let ext_w = to_wide(ext);
            dialog.SetDefaultExtension(PCWSTR(ext_w.as_ptr()))?;
        }

        if let Some(path) = initial {
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                let name_w = to_wide(name);
                dialog.SetFileName(PCWSTR(name_w.as_ptr()))?;
            }
            if let Some(folder) = path.parent().and_then(|s| s.to_str())
                && !folder.is_empty()
            {
                let folder_w = to_wide(folder);
                let item: IShellItem =
                    SHCreateItemFromParsingName(PCWSTR(folder_w.as_ptr()), None)?;
                dialog.SetFolder(&item)?;
            }
        }

        dialog.SetOptions(FOS_PATHMUSTEXIST | FOS_OVERWRITEPROMPT)?;

        if !show_was_accepted(dialog.Show(Some(hwnd)))? {
            return Ok(None);
        }

        let item: IShellItem = dialog.GetResult()?;
        shell_item_to_path(&item).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::show_was_accepted;
    use windows::Win32::Foundation::ERROR_CANCELLED;
    use windows::core::{Error, HRESULT};

    #[test]
    fn distinguishes_user_cancel_from_com_failure() {
        let cancelled = Error::from_hresult(HRESULT::from_win32(ERROR_CANCELLED.0));
        assert!(!show_was_accepted(Err(cancelled)).unwrap());

        let failure = Error::from_hresult(HRESULT(0x80004005u32 as i32));
        assert!(show_was_accepted(Err(failure)).is_err());
    }
}
