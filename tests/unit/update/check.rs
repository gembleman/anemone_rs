use super::super::{CHECKSUM_ASSET_NAME, UPDATE_ASSET_NAME, UpdateError, Version};
use super::{UpdateCheck, parse_releases};

fn v(text: &str) -> Version {
    text.parse().expect("유효한 버전이어야 한다")
}

fn release_json(tag: &str, assets: &[&str]) -> String {
    let assets: Vec<String> = assets
        .iter()
        .map(|name| {
            format!(
                r#"{{
                    "url": "https://api.github.com/repos/gembleman/anemone_rs/releases/assets/1",
                    "id": 1,
                    "name": "{name}",
                    "content_type": "application/octet-stream",
                    "size": 5534208,
                    "download_count": 0,
                    "browser_download_url": "https://github.com/gembleman/anemone_rs/releases/download/{tag}/{name}"
                }}"#
            )
        })
        .collect();

    format!(
        r#"{{
            "url": "https://api.github.com/repos/gembleman/anemone_rs/releases/1",
            "id": 1,
            "tag_name": "{tag}",
            "target_commitish": "master",
            "name": "{tag}",
            "draft": false,
            "prerelease": false,
            "created_at": "2026-07-25T00:00:00Z",
            "published_at": "2026-07-25T00:00:00Z",
            "html_url": "https://github.com/gembleman/anemone_rs/releases/tag/{tag}",
            "body": "릴리스 노트",
            "assets": [{}]
        }}"#,
        assets.join(",")
    )
}

fn release_list_json(releases: &[String]) -> String {
    format!("[{}]", releases.join(","))
}

fn single_release_json(tag: &str, assets: &[&str]) -> String {
    release_list_json(&[release_json(tag, assets)])
}

#[test]
fn a_newer_release_with_both_assets_is_offered() {
    let body = single_release_json("v0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]);

    let UpdateCheck::Available(update) = parse_releases(&body, &v("0.1.0")).unwrap() else {
        panic!("새 버전을 제공해야 한다");
    };

    assert_eq!(update.version, v("0.2.0"));
    assert!(update.asset_url.ends_with(UPDATE_ASSET_NAME));
    assert!(update.checksum_url.ends_with(CHECKSUM_ASSET_NAME));
    assert_eq!(
        update.release_page_url,
        "https://github.com/gembleman/anemone_rs/releases/tag/v0.2.0"
    );
}

#[test]
fn the_same_or_older_release_is_up_to_date() {
    let body = single_release_json("v0.1.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]);
    assert_eq!(
        parse_releases(&body, &v("0.1.0")).unwrap(),
        UpdateCheck::UpToDate
    );
    assert_eq!(
        parse_releases(&body, &v("0.9.0")).unwrap(),
        UpdateCheck::UpToDate
    );
}

#[test]
fn a_tag_without_the_v_prefix_is_handled() {
    let body = single_release_json("0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]);

    let UpdateCheck::Available(update) = parse_releases(&body, &v("0.1.0")).unwrap() else {
        panic!("v 없는 태그도 새 버전으로 인식해야 한다");
    };
    assert_eq!(update.version, v("0.2.0"));
}

#[test]
fn a_non_version_release_does_not_hide_the_latest_version() {
    let body = release_list_json(&[
        release_json("starter_kit", &["anemone_rs_starter_kit_v0.1.1.zip"]),
        release_json("v0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]),
    ]);

    let UpdateCheck::Available(update) = parse_releases(&body, &v("0.1.0")).unwrap() else {
        panic!("비버전 릴리스를 건너뛰고 최신 버전을 제공해야 한다");
    };
    assert_eq!(update.version, v("0.2.0"));
}

#[test]
fn the_highest_valid_version_is_selected_regardless_of_api_order() {
    let body = release_list_json(&[
        release_json("v0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]),
        release_json("v0.3.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]),
        release_json("v0.1.9", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]),
    ]);

    let UpdateCheck::Available(update) = parse_releases(&body, &v("0.1.0")).unwrap() else {
        panic!("가장 높은 유효 버전을 제공해야 한다");
    };
    assert_eq!(update.version, v("0.3.0"));
}

#[test]
fn a_release_with_only_the_full_zip_is_unsupported_not_up_to_date() {
    let body = single_release_json("v0.2.0", &["anemone_rs-v0.2.0-full.zip"]);

    let result = parse_releases(&body, &v("0.1.0")).unwrap();

    assert!(
        matches!(result, UpdateCheck::Unsupported { .. }),
        "조용히 최신으로 처리하면 배포 실수를 발견하지 못한다: {result:?}"
    );
}

#[test]
fn an_unsupported_result_carries_the_release_page_url() {
    let body = single_release_json("v0.2.0", &[UPDATE_ASSET_NAME]);

    match parse_releases(&body, &v("0.1.0")).unwrap() {
        UpdateCheck::Unsupported {
            release_page_url, ..
        } => {
            assert_eq!(
                release_page_url,
                "https://github.com/gembleman/anemone_rs/releases/tag/v0.2.0"
            );
        }
        other => panic!("Unsupported여야 한다: {other:?}"),
    }
}

#[test]
fn a_release_without_the_checksum_is_unsupported() {
    let body = single_release_json("v0.2.0", &[UPDATE_ASSET_NAME]);
    assert!(matches!(
        parse_releases(&body, &v("0.1.0")).unwrap(),
        UpdateCheck::Unsupported { .. }
    ));
}

#[test]
fn partial_name_matches_are_not_accepted() {
    let body = single_release_json("v0.2.0", &["anemone_rs-x86_64-pc-windows-msvc.exe.bak"]);
    assert!(matches!(
        parse_releases(&body, &v("0.1.0")).unwrap(),
        UpdateCheck::Unsupported { .. }
    ));
}

#[test]
fn draft_and_prerelease_flags_suppress_the_update() {
    for flag in ["draft", "prerelease"] {
        let body = single_release_json("v0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME])
            .replace(&format!("\"{flag}\": false"), &format!("\"{flag}\": true"));
        assert_eq!(
            parse_releases(&body, &v("0.1.0")).unwrap(),
            UpdateCheck::UpToDate,
            "{flag} 릴리스는 제공하지 않아야 한다"
        );
    }
}

#[test]
fn asset_urls_outside_the_allowed_hosts_are_rejected() {
    let body = single_release_json("v0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]).replace(
        "https://github.com/gembleman",
        "https://evil.example.com/gembleman",
    );

    assert!(matches!(
        parse_releases(&body, &v("0.1.0")),
        Err(UpdateError::UntrustedUrl(_))
    ));
}

#[test]
fn malformed_payloads_are_reported_as_parse_errors() {
    for body in ["", "{", "{}", r#"{"tag_name": "not-a-version"}"#] {
        assert!(
            matches!(
                parse_releases(body, &v("0.1.0")),
                Err(UpdateError::Parse(_))
            ),
            "{body:?}는 파싱 오류여야 한다"
        );
    }
}

#[test]
fn a_list_with_only_non_version_releases_is_up_to_date() {
    let body = release_list_json(&[release_json("starter_kit", &[])]);
    assert_eq!(
        parse_releases(&body, &v("0.1.0")).unwrap(),
        UpdateCheck::UpToDate
    );
}

#[test]
fn unknown_fields_do_not_break_parsing() {
    let body = single_release_json("v0.2.0", &[UPDATE_ASSET_NAME, CHECKSUM_ASSET_NAME]).replace(
        r#""body": "릴리스 노트""#,
        r#""body": "노트", "future_field": {"nested": [1,2,3]}"#,
    );

    assert!(matches!(
        parse_releases(&body, &v("0.1.0")).unwrap(),
        UpdateCheck::Available(_)
    ));
}
