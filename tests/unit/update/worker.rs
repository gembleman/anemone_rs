use super::*;

fn null_hwnd() -> HWND {
    std::ptr::null_mut()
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

#[test]
fn progress_starts_at_zero_received_with_an_unknown_total() {
    let worker = UpdateWorker::spawn(null_hwnd(), 0x8000, 0x8001);
    let progress = worker.progress();
    assert_eq!(progress.received, 0);
    assert_eq!(progress.total, None);
    worker.shutdown();
}

#[test]
fn a_request_sent_to_a_live_worker_is_fully_processed_before_shutdown_returns() {
    let worker = UpdateWorker::spawn(null_hwnd(), 0x8000, 0x8001);
    let destination = std::env::temp_dir().join(format!(
        "anemone-update-worker-live-{}.exe",
        std::process::id()
    ));
    let update = AvailableUpdate {
        version: Version::current(),
        asset_url: "http://evil.example.com/app.exe".to_string(),
        checksum_url: "http://evil.example.com/app.exe.sha256".to_string(),
        release_page_url: String::new(),
    };

    let sent = worker.request(UpdateRequest::Download {
        update,
        destination: destination.clone(),
    });
    assert!(sent.is_ok(), "살아있는 워커는 요청을 받아야 한다");
    worker.shutdown();

    let results = worker.drain_results();
    assert_eq!(
        results.len(),
        1,
        "요청이 완전히 처리되어 결과가 하나 있어야 한다"
    );
    match &results[0] {
        UpdateOutcome::Download(Err(UpdateError::UntrustedUrl(_))) => {}
        UpdateOutcome::Download(other) => {
            panic!("신뢰할 수 없는 URL은 즉시 거부되어야 한다: {other:?}")
        }
        UpdateOutcome::Check { .. } => panic!("Download 요청인데 Check 결과가 돌아왔다"),
    }
    assert!(!destination.exists());
}

#[test]
fn a_fresh_progress_slot_reports_zero_received_and_unknown_total() {
    let slot = ProgressSlot::new();
    let progress = slot.load();
    assert_eq!(progress.received, 0);
    assert_eq!(progress.total, None);
}

#[test]
fn storing_progress_with_a_known_total_round_trips() {
    let slot = ProgressSlot::new();
    slot.store(DownloadProgress {
        received: 512,
        total: Some(2048),
    });
    let progress = slot.load();
    assert_eq!(progress.received, 512);
    assert_eq!(progress.total, Some(2048));
}

#[test]
fn resetting_progress_clears_previous_values() {
    let slot = ProgressSlot::new();
    slot.store(DownloadProgress {
        received: 1000,
        total: Some(1000),
    });
    slot.reset();
    let progress = slot.load();
    assert_eq!(progress.received, 0);
    assert_eq!(progress.total, None);
}

#[test]
fn storing_progress_without_a_total_reports_none_not_a_sentinel_collision() {
    let slot = ProgressSlot::new();
    slot.store(DownloadProgress {
        received: 10,
        total: None,
    });
    assert_eq!(slot.load().total, None);
}

#[tokio::test]
async fn an_untrusted_download_url_yields_an_untrusted_url_outcome() {
    let progress = ProgressSlot::new();
    progress.store(DownloadProgress {
        received: 999,
        total: Some(999),
    });
    let destination = std::env::temp_dir().join(format!(
        "anemone-update-worker-untrusted-{}.exe",
        std::process::id()
    ));

    let update = AvailableUpdate {
        version: Version::current(),
        asset_url: "http://evil.example.com/app.exe".to_string(),
        checksum_url: "http://evil.example.com/app.exe.sha256".to_string(),
        release_page_url: String::new(),
    };
    let outcome = UpdateWorker::handle_request(
        UpdateRequest::Download {
            update,
            destination: destination.clone(),
        },
        &progress,
        0,
        0x8001,
    )
    .await;

    match outcome {
        UpdateOutcome::Download(result) => match result {
            Err(UpdateError::UntrustedUrl(_)) => {}
            other => panic!("신뢰할 수 없는 URL은 즉시 거부되어야 한다: {other:?}"),
        },
        UpdateOutcome::Check { .. } => panic!("Download 요청인데 Check 결과가 돌아왔다"),
    }
    assert!(!destination.exists());
    assert_eq!(progress.load().received, 0);
    assert_eq!(progress.load().total, None);
}
