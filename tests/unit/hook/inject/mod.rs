use super::*;

#[test]
fn self_process_is_native_bitness() {
    let arch = unsafe { detect_arch(std::process::id()) }.expect("self arch");
    assert_eq!(arch, Arch::X64, "anemone은 x64 전용 빌드다");
}

#[test]
fn wait_failed_is_not_reported_as_timeout_and_keeps_win32_error() {
    let error = io::Error::from_raw_os_error(6);
    let result = classify_wait_result(WAIT_FAILED, Some(error));
    match result {
        Err(InjectError::WaitFailed(error)) => assert_eq!(error.raw_os_error(), Some(6)),
        other => panic!("expected WaitFailed, got {other:?}"),
    }
    assert!(matches!(
        classify_wait_result(WAIT_TIMEOUT, None),
        Err(InjectError::Timeout)
    ));
}

#[test]
fn wait_object_0_is_success() {
    assert!(classify_wait_result(WAIT_OBJECT_0, None).is_ok());
}

#[test]
fn an_unexpected_wait_status_is_reported_as_wait_failed() {
    const BOGUS_STATUS: u32 = 0x1234;
    let result = classify_wait_result(BOGUS_STATUS, None);
    match result {
        Err(InjectError::WaitFailed(error)) => {
            assert!(error.to_string().contains("1234"));
        }
        other => panic!("expected WaitFailed, got {other:?}"),
    }
}

#[test]
fn opening_a_nonexistent_process_reports_open_process_error() {
    let result = open_process(u32::MAX);
    assert!(matches!(result, Err(InjectError::OpenProcess(_))));
}

#[test]
fn last_win_error_reflects_the_most_recent_failure() {
    let _ = unsafe { windows_sys::Win32::System::Threading::OpenProcess(0, 0, u32::MAX) };
    assert_ne!(last_win_error().raw_os_error(), Some(0));
}
