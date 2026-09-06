use super::*;
use std::fs::OpenOptions;
use std::time::Instant;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Threading::WaitForSingleObject;

#[test]
fn wait_connect_times_out_without_client() {
    let server = PipeServer::create(0x5EED_C0DE).expect("파이프 생성");
    let started = Instant::now();
    let result = server.wait_connect_within(Duration::from_millis(300));
    assert!(
        matches!(result, Err(PipeError::ConnectTimeout)),
        "ConnectTimeout을 기대했는데 {result:?}"
    );
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn wait_connect_accepts_clients_on_both_pipes() {
    let pid = 0x5EED_C0DF;
    let server = PipeServer::create(pid).expect("파이프 생성");

    let clients = std::thread::spawn(move || {
        for (prefix, write) in [(HOOK_PIPE, true), (HOST_PIPE, false)] {
            let name = format!("{prefix}{pid}");
            let mut options = OpenOptions::new();
            let file = loop {
                let opened = if write {
                    options.read(false).write(true).open(&name)
                } else {
                    options.read(true).write(false).open(&name)
                };
                match opened {
                    Ok(file) => break file,
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            };
            std::mem::forget(file);
        }
    });

    server
        .wait_connect_within(Duration::from_secs(5))
        .expect("양쪽 파이프 모두 접속돼야 한다");
    clients.join().expect("클라이언트 스레드");
}

#[test]
fn late_client_still_observes_pipe_available_signal() {
    let pid = 0x5EED_C0E0;
    let server = PipeServer::create(pid).expect("파이프 생성");

    let name = pipe_name(PIPE_AVAILABLE_EVENT, pid);
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    assert!(!event.is_null(), "이벤트를 열지 못했다");

    let wait = unsafe { WaitForSingleObject(event, 500) };
    unsafe {
        let _ = CloseHandle(event);
    }
    assert_eq!(
        wait, WAIT_OBJECT_0,
        "create가 이벤트 핸들을 세션 내내 열어 두지 않아 신호가 유실됐다"
    );

    drop(server);
}
