use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use super::{
    CHECKSUM_ASSET_NAME, UPDATE_ASSET_NAME, UpdateError, build_client, ensure_trusted_url,
};

fn url(text: &str) -> reqwest::Url {
    reqwest::Url::parse(text).expect("유효한 URL이어야 한다")
}

#[test]
fn github_hosts_are_trusted_over_https() {
    for text in [
        "https://api.github.com/repos/gembleman/anemone_rs/releases/latest",
        "https://github.com/gembleman/anemone_rs/releases/download/v0.1.0/app.exe",
        "https://objects.githubusercontent.com/some/path",
        "https://release-assets.githubusercontent.com/some/path",
    ] {
        assert!(
            ensure_trusted_url(&url(text)).is_ok(),
            "{text}는 허용해야 한다"
        );
    }
}

#[test]
fn plain_http_is_rejected() {
    assert!(matches!(
        ensure_trusted_url(&url("http://github.com/gembleman/anemone_rs")),
        Err(UpdateError::UntrustedUrl(_))
    ));
}

#[test]
fn lookalike_hosts_do_not_pass_the_check() {
    for text in [
        "https://evil.example.com/api.github.com/releases",
        "https://api.github.com.evil.example.com/releases",
        "https://notgithub.com/gembleman",
        "https://githubusercontent.com/path",
    ] {
        assert!(
            matches!(
                ensure_trusted_url(&url(text)),
                Err(UpdateError::UntrustedUrl(_))
            ),
            "{text}는 거부해야 한다"
        );
    }
}

#[test]
fn the_checksum_asset_name_derives_from_the_update_asset_name() {
    assert_eq!(CHECKSUM_ASSET_NAME, format!("{UPDATE_ASSET_NAME}.sha256"));
    assert!(UPDATE_ASSET_NAME.ends_with(".exe"));
}

#[tokio::test]
async fn a_redirect_to_an_untrusted_host_is_not_followed() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("로컬 리스너");
    let address = listener.local_addr().unwrap();
    let response = b"HTTP/1.1 302 Found\r\nLocation: https://evil.example.com/payload\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("연결 수락");
        let mut buf = [0u8; 1024];
        let _ = stream.read(&mut buf);
        let _ = stream.write_all(&response);
    });

    let client = build_client(Duration::from_secs(5)).expect("클라이언트 생성");
    let result = client.get(format!("http://{address}/")).send().await;

    assert!(
        result.is_err(),
        "신뢰할 수 없는 호스트로의 리다이렉트는 정책이 거부해야 한다"
    );
}

#[tokio::test]
async fn a_redirect_chain_longer_than_five_hops_is_rejected() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("로컬 리스너");
    let address = listener.local_addr().unwrap();
    let url = format!("http://{address}/");
    let redirect_response = format!(
        "HTTP/1.1 302 Found\r\nLocation: {url}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .into_bytes();

    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            if stream.write_all(&redirect_response).is_err() {
                break;
            }
        }
    });

    let client = build_client(Duration::from_secs(5)).expect("클라이언트 생성");
    let result = client.get(url).send().await;

    assert!(
        result.is_err(),
        "자기 자신으로 무한히 리다이렉트하면 5홉 제한에서 거부되어야 한다"
    );
}
