use super::*;

#[test]
fn prepare_eztrans_reports_a_missing_flat_dictionary_instead_of_panicking() {
    let result = prepare_eztrans(
        "C:/definitely/missing/JisJK.flat.bin",
        "C:/definitely/missing/Ehnd",
    );
    let error = result.expect_err("사전 파일이 없으므로 초기화가 실패해야 한다");
    assert!(
        error.contains("JisJK.flat.bin") || error.contains("평면 사전"),
        "error: {error}"
    );
}

#[test]
fn translate_with_eztrans_reports_engine_not_initialized_before_any_successful_prepare() {
    let result = translate_with_eztrans("こんにちは", Language::Jpn, Language::Kor);
    assert!(matches!(
        result,
        Err(TranslationError::EngineNotInitialized("EzTrans"))
    ));
}

#[test]
fn the_initialization_gate_can_be_locked_and_released_from_multiple_callers() {
    {
        let _guard = eztrans_initialization_gate().lock().unwrap();
    }
    let _guard = eztrans_initialization_gate().lock().unwrap();
}
