use super::super::{SettingsDialog, TAB_HOTKEYS, TAB_TRANSLATION, ctrl_id, with_settings_instance};

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_scrolling_moves_every_child_exactly_once() {
    use crate::config::Config;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, GetWindowRect, IsWindow,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(self.0) != 0 } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn control(dialog: HWND, id: u16) -> HWND {
        let hwnd = unsafe { GetDlgItem(dialog, id as i32) };
        assert!(!hwnd.is_null(), "control {id} not found");
        hwnd
    }

    fn top_of(dialog: HWND, id: u16) -> i32 {
        let mut rect = Default::default();
        unsafe {
            assert_ne!(GetWindowRect(control(dialog, id), &mut rect), 0);
        }
        rect.top
    }

    let mut config = Config::default();
    config.translation.engine = "local_engine".into();
    let hwnd = SettingsDialog::show(
        unsafe { GetDesktopWindow() },
        crate::app::config_state::ConfigState::new(config).begin_session(),
        None,
    )
    .unwrap();
    let _dialog = DialogGuard(hwnd);

    let probes = [
        ctrl_id::TRANS_ENGINE,
        ctrl_id::TRANSLATION_GROUP,
        ctrl_id::LOCAL_ENGINE_PATH_EDIT,
        ctrl_id::LOCAL_ENGINE_WARNING_LABEL,
        ctrl_id::APPLY,
    ];

    with_settings_instance(|instance| {
        instance.switch_tab(TAB_TRANSLATION);
    });

    let before: Vec<i32> = probes.iter().map(|&id| top_of(hwnd, id)).collect();

    const DELTA: i32 = 40;
    with_settings_instance(|instance| {
        instance.scroll_max = 200;
        instance.scroll_to(DELTA);
    });

    let after: Vec<i32> = probes.iter().map(|&id| top_of(hwnd, id)).collect();
    for ((&id, &was), &now) in probes.iter().zip(&before).zip(&after) {
        assert_eq!(
            was - now,
            DELTA,
            "컨트롤 {id}이(가) {}px 이동했습니다(기대 {DELTA}px). \
             중복 등록이면 2배, 누락이면 0px가 됩니다.",
            was - now
        );
    }

    with_settings_instance(|instance| {
        instance.scroll_to(0);
    });
    let restored: Vec<i32> = probes.iter().map(|&id| top_of(hwnd, id)).collect();
    assert_eq!(
        restored, before,
        "스크롤 왕복 후 위치가 원래대로 돌아오지 않았습니다"
    );
}

#[test]
#[ignore = "requires a Win32 desktop and embedded dialog resources"]
fn win32_reset_scroll_offset_restores_child_positions() {
    use crate::config::Config;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GetDesktopWindow, GetDlgItem, GetWindowRect, IsWindow,
    };

    struct DialogGuard(HWND);

    impl Drop for DialogGuard {
        fn drop(&mut self) {
            if unsafe { IsWindow(self.0) != 0 } {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
    }

    fn top_of(dialog: HWND, id: u16) -> i32 {
        let mut rect = Default::default();
        unsafe {
            let control = GetDlgItem(dialog, id as i32);
            assert!(!control.is_null(), "control {id} not found");
            assert_ne!(GetWindowRect(control, &mut rect), 0);
        }
        rect.top
    }

    let hwnd = SettingsDialog::show(
        unsafe { GetDesktopWindow() },
        crate::app::config_state::ConfigState::new(Config::default()).begin_session(),
        None,
    )
    .unwrap();
    let _dialog = DialogGuard(hwnd);

    with_settings_instance(|instance| {
        instance.switch_tab(TAB_HOTKEYS);
    });
    let baseline = top_of(hwnd, ctrl_id::HOTKEYS_LIST);

    with_settings_instance(|instance| {
        instance.scroll_max = 200;
        instance.scroll_to(60);
    });
    assert_eq!(
        baseline - top_of(hwnd, ctrl_id::HOTKEYS_LIST),
        60,
        "스크롤이 적용되지 않아 복원 검사가 무의미합니다"
    );

    with_settings_instance(|instance| {
        instance.reset_scroll_offset();
        assert_eq!(instance.scroll_pos, 0);
    });
    assert_eq!(
        top_of(hwnd, ctrl_id::HOTKEYS_LIST),
        baseline,
        "reset_scroll_offset이 자식 컨트롤을 원점으로 되돌리지 않았습니다"
    );
}
