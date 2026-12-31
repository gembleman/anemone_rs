use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use super::super::{install, replace_folder};
use super::{InstallError, InstallPaths, Progress, Server, fresh_dir, names_in, zip_of};
use crate::translation::LocalEngineConfig;
use crate::translation::local_engine::{
    PACKAGE, installed_version, recorded_identity, shared,
    tests::{
        build_fake_engine, exclusive_shared_helper, release_shared_helper, use_built_host_program,
        use_fake_host_program,
    },
    while_stopped,
};

#[test]
fn installs_the_engine_folder_into_an_empty_place() {
    use_fake_host_program();
    let directory = fresh_dir("install");
    let target = directory.join("hdTrans");
    let server = Server::serving(zip_of(&[
        ("hdTransEngine.dll", b"library"),
        ("hdtrans-data\\user\\config.txt", b"shipped"),
    ]));
    server
        .install_into(&target, &AtomicBool::new(false), &|_| {})
        .unwrap();
    assert_eq!(names_in(&directory), ["hdTrans"]);
    assert!(target.join("hdTransEngine.dll").is_file());
    assert!(target.join("hdtrans-data/user/config.txt").is_file());
}

#[test]
fn only_a_newer_engine_replaces_the_installed_one() {
    use_fake_host_program();
    let directory = fresh_dir("versions");
    let target = directory.join("hdTrans");
    let library = target.join("hdTransEngine.dll");
    let snapshot = target.join("hdtrans-data").join("dicts.hdsnap");
    std::fs::create_dir_all(snapshot.parent().unwrap()).unwrap();
    std::fs::write(&snapshot, b"old").unwrap();
    let versioned = std::path::Path::new(&std::env::var_os("SystemRoot").unwrap())
        .join("System32")
        .join("kernel32.dll");
    std::fs::copy(versioned, &library).unwrap();
    let installed = installed_version(&target).unwrap().to_string();
    let update = |version: &str| {
        Server::serving(zip_of(&[("hdTransEngine.dll", b"new")])).install_version(
            version,
            &target,
            &AtomicBool::new(false),
            &|_| {},
        )
    };
    for version in ["v1.0.0", installed.as_str()] {
        assert!(matches!(update(version), Err(InstallError::UpToDate(_))));
        assert!(snapshot.is_file());
    }
    std::fs::remove_file(&snapshot).unwrap();
    update(&installed).unwrap();
    assert_eq!(std::fs::read(&library).unwrap(), b"new");
    std::fs::write(&library, b"unversioned").unwrap();
    update("v0.0.1").unwrap();
    assert_eq!(std::fs::read(&library).unwrap(), b"new");
}

#[test]
fn an_engine_that_does_not_start_leaves_the_installed_one() {
    use_fake_host_program();
    let directory = fresh_dir("unusable");
    let target = directory.join("hdTrans");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("hdTransEngine.dll"), b"old").unwrap();
    let result = Server::serving(zip_of(&[("hdTransEngine.dll", b"new"), ("refuse", b"")]))
        .install_into(&target, &AtomicBool::new(false), &|_| {});
    assert!(matches!(result, Err(InstallError::Unusable(_))));
    assert_eq!(
        std::fs::read(target.join("hdTransEngine.dll")).unwrap(),
        b"old"
    );
    assert_eq!(names_in(&directory), ["hdTrans"]);
}

#[test]
fn an_engine_that_appeared_without_consent_is_kept() {
    let directory = fresh_dir("consent");
    let paths = InstallPaths::for_target(&directory.join("hdTrans"));
    std::fs::create_dir_all(&paths.target).unwrap();
    std::fs::write(paths.target.join("hdTransEngine.dll"), b"old").unwrap();
    assert!(matches!(
        paths.ensure_replaceable(false),
        Err(InstallError::AlreadyInstalled)
    ));
    paths.ensure_replaceable(true).unwrap();
}

#[test]
fn a_reinstall_keeps_the_files_of_the_user() {
    use_fake_host_program();
    let directory = fresh_dir("reinstall");
    let target = directory.join("hdTrans");
    let user = target.join("hdtrans-data").join("user");
    std::fs::create_dir_all(user.join("nested")).unwrap();
    for (name, text) in [
        ("config.txt", "mine"),
        ("nested/words.txt", "words"),
        ("words.example.txt", "old example"),
        (
            "hdtrans.config.yaml",
            &format!(
                "dicts: ../DICTS.txt\nuserdict: [., ../games, '{}']\nehnd: ../../my-ehnd\n",
                target.join("my-words.txt").to_string_lossy().to_uppercase()
            ),
        ),
        ("../dicts.txt", "old dicts"),
        ("../games/game.txt", "game"),
        ("../../my-ehnd/filter.txt", "filter"),
        ("../../my-words.txt", "my words"),
    ] {
        std::fs::create_dir_all(user.join(name).parent().unwrap()).unwrap();
        std::fs::write(user.join(name), text).unwrap();
    }
    std::fs::write(target.join("hdTransEngine.dll"), b"old").unwrap();
    let server = Server::serving(zip_of(&[
        ("hdTransEngine.dll", b"new"),
        ("hdtrans-data/dicts.txt", b"new dicts"),
        ("hdtrans-data/user/config.txt", b"shipped"),
        ("hdtrans-data/user/words.example.txt", b"new example"),
    ]));
    server
        .install_into(&target, &AtomicBool::new(false), &|_| {})
        .unwrap();
    let text = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();
    assert_eq!(text(&target.join("hdTransEngine.dll")), "new");
    assert_eq!(text(&user.join("config.txt")), "mine");
    assert_eq!(text(&user.join("nested/words.txt")), "words");
    assert_eq!(text(&user.join("words.example.txt")), "new example");
    assert_eq!(text(&target.join("hdtrans-data/dicts.txt")), "new dicts");
    assert_eq!(text(&target.join("hdtrans-data/games/game.txt")), "game");
    assert_eq!(text(&target.join("my-ehnd/filter.txt")), "filter");
    assert_eq!(text(&target.join("my-words.txt")), "my words");
}

#[test]
fn cancel_before_the_swap_keeps_the_folder_as_it_was() {
    use_fake_host_program();
    let directory = fresh_dir("late_cancel");
    let target = directory.join("hdTrans");
    let server = Server::serving(zip_of(&[("hdTransEngine.dll", b"library")]));
    let cancelled = AtomicBool::new(false);
    let result = server.install_into(&target, &cancelled, &|progress| {
        if progress == Progress::WaitingForEngine {
            cancelled.store(true, Ordering::SeqCst);
        }
    });
    assert!(matches!(result, Err(InstallError::Cancelled)));
    assert_eq!(names_in(&directory), Vec::<String>::new());
}

#[test]
fn replaces_the_folder_of_a_running_engine() {
    let _exclusive = exclusive_shared_helper();
    let directory = fresh_dir("running");
    let paths = InstallPaths::for_target(&directory.join("hdTrans"));
    let update = directory.join("update");
    for folder in [&paths.target, &update] {
        std::fs::create_dir_all(folder).unwrap();
        build_fake_engine(folder);
    }
    std::fs::write(update.join("new"), b"new").unwrap();
    let config = LocalEngineConfig {
        folder: paths.target.to_string_lossy().into_owned(),
    };
    let process = shared(&config).unwrap();
    let never = AtomicBool::new(false);
    process.ensure_started(&never).unwrap();
    assert!(recorded_identity(&config).is_some());
    assert!(std::fs::rename(&paths.target, directory.join("moved")).is_err());

    while_stopped(&never, || replace_folder(&update, &paths))
        .unwrap()
        .unwrap();

    assert!(recorded_identity(&config).is_none());
    assert!(paths.target.join("new").is_file());
    assert!(paths.previous.is_dir());
    process.ensure_started(&never).unwrap();
    release_shared_helper();
    drop(process);
}

#[test]
#[ignore = "downloads the published engine package"]
fn installs_the_published_package_and_translates() {
    let _exclusive = exclusive_shared_helper();
    use_built_host_program();
    let directory = fresh_dir("published");
    let target = directory.join("hdTrans");
    let never = AtomicBool::new(false);
    let started = Instant::now();
    install(
        PACKAGE.latest(),
        &InstallPaths::for_target(&target),
        false,
        &never,
        &|_| {},
    )
    .unwrap();
    println!("install: {:?}", started.elapsed());
    let again = install(
        PACKAGE.latest(),
        &InstallPaths::for_target(&target),
        true,
        &never,
        &|_| {},
    );
    assert!(matches!(again, Err(InstallError::UpToDate(_))));
    let config = LocalEngineConfig {
        folder: target.to_string_lossy().into_owned(),
    };
    for start in ["first", "second"] {
        let started = Instant::now();
        let reply = shared(&config)
            .unwrap()
            .translate_lines(&["私は学生です。", "", "美味しいケーキを食べたい!"], &never)
            .unwrap();
        println!("{start} start: {:?} {:?}", started.elapsed(), reply.lines);
        assert_eq!(reply.lines[0], "저는 학생입니다.");
        assert!(reply.identity.is_some());
        assert_eq!(reply.lines.len(), 3);
        while_stopped(&never, || ()).unwrap();
    }
    println!("{:?}", names_in(&target));
    release_shared_helper();
}
