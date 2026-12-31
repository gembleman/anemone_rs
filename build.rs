use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

fn main() {
    let mut res = winresource::WindowsResource::new();
    res.add_toolkit_include(true);
    res.set_manifest_file("app.manifest");
    res.set_icon("assets/Anemone.ico");
    let settings_rc = fs::read_to_string("resources/settings.rc")
        .expect("Failed to read settings dialog resource");
    res.append_rc_content(&settings_rc);
    let glossary_rc = fs::read_to_string("resources/glossary.rc")
        .expect("Failed to read glossary dialog resource");
    res.append_rc_content(&glossary_rc);
    let file_trans_progress_rc = fs::read_to_string("resources/file_trans_progress.rc")
        .expect("Failed to read file translation progress dialog resource");
    res.append_rc_content(&file_trans_progress_rc);
    let file_trans_rc = fs::read_to_string("resources/file_trans.rc")
        .expect("Failed to read file translation dialog resource");
    res.append_rc_content(&file_trans_rc);
    let translate_rc = fs::read_to_string("resources/translate.rc")
        .expect("Failed to read translation dialog resource");
    res.append_rc_content(&translate_rc);
    let backlog_rc =
        fs::read_to_string("resources/backlog.rc").expect("Failed to read backlog dialog resource");
    res.append_rc_content(&backlog_rc);
    let hook_find_rc = fs::read_to_string("resources/hook_find.rc")
        .expect("Failed to read hook find dialog resource");
    res.append_rc_content(&hook_find_rc);
    res.compile().expect("Failed to compile Windows resources");

    println!("cargo:rerun-if-changed=assets/Anemone.ico");
    println!("cargo:rerun-if-changed=resources/settings.rc");
    println!("cargo:rerun-if-changed=resources/glossary.rc");
    println!("cargo:rerun-if-changed=resources/file_trans_progress.rc");
    println!("cargo:rerun-if-changed=resources/file_trans.rc");
    println!("cargo:rerun-if-changed=resources/translate.rc");
    println!("cargo:rerun-if-changed=resources/backlog.rc");
    println!("cargo:rerun-if-changed=resources/hook_find.rc");

    detect_server_private();
    build_release_hooks();
    embed_published_hook_checksums();
}

fn embed_published_hook_checksums() {
    let published = env::var("ANEMONE_GITHUB_RELEASE").as_deref() == Ok("1")
        && env::var("PROFILE").as_deref() == Ok("release");
    let checksums = if published {
        fs::read_to_string("target/x86_64-pc-windows-msvc/release/hook/SHA256SUMS")
            .expect("Failed to read hook checksums")
    } else {
        String::new()
    };
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out_dir.join("hook_files.sha256"), checksums)
        .expect("Failed to write hook checksums");
}

fn build_release_hooks() {
    println!("cargo:rerun-if-changed=scripts/run_with_hooks.ps1");
    println!("cargo:rerun-if-changed=scripts/build_hooks.ps1");
    println!("cargo:rerun-if-env-changed=ANEMONE_GITHUB_RELEASE");
    println!("cargo:rerun-if-env-changed=CARGO_ENCODED_RUSTFLAGS");

    if env::var("PROFILE").as_deref() != Ok("release")
        || env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc")
    {
        return;
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let hook_dir = manifest_dir.join("../eztrans_scratch/lunahook_rs");
    println!(
        "cargo:rerun-if-changed={}",
        hook_dir.join("Cargo.toml").display()
    );
    println!("cargo:rerun-if-changed={}", hook_dir.join("src").display());
    println!("cargo:rerun-if-changed=tools/inject32/Cargo.toml");
    println!("cargo:rerun-if-changed=tools/inject32/src");

    let script = manifest_dir.join("scripts/run_with_hooks.ps1");
    let status = Command::new("pwsh")
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(&script)
        .args(["-BuildOnly", "-Profile", "release"])
        .status()
        .unwrap_or_else(|error| panic!("후킹 빌드 스크립트를 실행할 수 없습니다: {error}"));

    assert!(
        status.success(),
        "release 후킹 바이너리 빌드에 실패했습니다"
    );
}

fn detect_server_private() {
    println!("cargo::rustc-check-cfg=cfg(server_private)");

    const PRIVATE_SOURCES: [&str; 9] = [
        "src/translation/local_engine.rs",
        "src/translation/local_engine_host.rs",
        "src/translation/server_engine.rs",
        "src/translation/server_usage.rs",
        "src/translation/server_signup.rs",
        "src/translation/tls_pin.rs",
        "src/dialogs/settings/server_signup.rs",
        "src/config/secret.rs",
        "src/config/secret_key.rs",
    ];

    for path in PRIVATE_SOURCES {
        println!("cargo:rerun-if-changed={path}");
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let missing: Vec<&str> = PRIVATE_SOURCES
        .into_iter()
        .filter(|path| !manifest_dir.join(path).exists())
        .collect();

    match missing.len() {
        0 => println!("cargo::rustc-cfg=server_private"),
        n if n < PRIVATE_SOURCES.len() => panic!(
            "비공개 엔진 모듈이 일부만 있습니다. 누락: {}. \
             전부 채우거나 전부 지워 주세요.",
            missing.join(", ")
        ),
        _ => {}
    }
}
