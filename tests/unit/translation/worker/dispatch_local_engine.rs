use super::*;

fn fake_local_engine_request(
    case: &str,
    text: String,
) -> (crate::temp_path::TempPath, TranslationRequest) {
    use crate::translation::local_engine::tests::{build_fake_engine, fresh_dir};

    let directory = fresh_dir(case);
    build_fake_engine(&directory);
    let config = crate::config::TranslationConfig {
        local_engine_path: directory.to_string_lossy().into_owned(),
        postprocess_dictionary: vec![crate::config::PostprocessEntry {
            source: "t:".into(),
            target: "T:".into(),
        }],
        ..Default::default()
    };
    let job = crate::translation::PreparedJob::from_config(&config).unwrap();
    let request = TranslationRequest {
        id: 1,
        text: text.into(),
        job,
    };
    (directory, request)
}

fn test_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn only_a_settled_local_engine_result_gets_a_cache_id() {
    let _exclusive = crate::translation::local_engine::tests::exclusive_shared_helper();
    let (_directory, mut request) =
        fake_local_engine_request("worker_unsettled", "a\nUNSETTLED b".into());
    let runtime = test_runtime();
    let client = crate::translation::http_common::create_client();
    let run = |request: &TranslationRequest| {
        runtime
            .block_on(TranslationDispatch::translate_identified(request, &client))
            .unwrap()
    };

    let unsettled = run(&request);
    assert_eq!(unsettled.text, "T:a\nT:UNSETTLED b");
    assert_eq!(unsettled.cache_engine_id, None);

    request.text = "a\r\nb\r\nc".into();
    assert_eq!(run(&request).text, "T:a\r\nT:b\r\nT:c");

    request.text = "a".into();
    let complete = run(&request);
    assert!(
        complete
            .cache_engine_id
            .unwrap()
            .starts_with("local_engine:")
    );
    crate::translation::local_engine::tests::release_shared_helper();
}

#[test]
fn a_dropped_local_engine_translation_stops_before_the_next_chunk() {
    let _exclusive = crate::translation::local_engine::tests::exclusive_shared_helper();
    let mut lines = vec!["SLOW a"];
    lines.resize(1001, "a");
    let (directory, request) = fake_local_engine_request("worker_superseded", lines.join("\n"));
    let runtime = test_runtime();
    let client = crate::translation::http_common::create_client();

    let process = request.job.engine().local_engine().unwrap();
    crate::translation::local_engine::shared(process)
        .unwrap()
        .ensure_started(&std::sync::atomic::AtomicBool::new(false))
        .unwrap();

    runtime.block_on(async {
        let translation = TranslationDispatch::translate_identified(&request, &client);
        assert!(
            tokio::time::timeout(Duration::from_millis(700), translation)
                .await
                .is_err()
        );
        tokio::time::sleep(Duration::from_millis(2000)).await;
    });

    assert_eq!(
        std::fs::read_to_string(directory.join("requests.log")).unwrap(),
        "1000\n"
    );
    crate::translation::local_engine::tests::release_shared_helper();
}
