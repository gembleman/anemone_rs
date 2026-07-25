use super::*;

fn null_hwnd() -> HWND {
    HWND(std::ptr::null_mut())
}

#[test]
fn shutdown_without_any_request_does_not_hang() {
    let worker = UpdateWorker::spawn(null_hwnd(), 0x8000, 0x8001);
    worker.shutdown();
}

#[test]
fn request_after_shutdown_reports_worker_unavailable() {
    let worker = UpdateWorker::spawn(null_hwnd(), 0x8000, 0x8001);
    worker.shutdown();

    let result = worker.request(UpdateRequest::Check {
        current: Version::current(),
        trigger: CheckTrigger::Auto,
    });
    assert!(matches!(result, Err(UpdateRequestError::WorkerUnavailable)));
}

#[test]
fn drain_results_is_empty_when_nothing_has_completed_yet() {
    let worker = UpdateWorker::spawn(null_hwnd(), 0x8000, 0x8001);
    assert!(worker.drain_results().is_empty());
    worker.shutdown();
}
