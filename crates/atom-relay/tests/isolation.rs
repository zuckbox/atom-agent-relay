//! 분리 고정(설계(docs/concepts.md) R1·18-8 S4·S8): 다른 atom-* 크레이트에 의존하지 않고(엔진·장부·계좌 DB와 분리),
//! 프로세스를 띄우는 코드가 없다(글로 아무것도 실행하지 않음).
#![allow(clippy::unwrap_used)]

#[test]
fn no_atom_dependencies_and_no_exec() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let toml = std::fs::read_to_string(format!("{dir}/Cargo.toml")).unwrap();
    let deps = toml
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("[dev-dependencies]")
        .next()
        .unwrap();
    assert!(
        !deps.contains("atom-"),
        "atom-relay는 다른 atom-* 크레이트에 의존하지 않는다"
    );
    for f in [
        "lib.rs",
        "api.rs",
        "db.rs",
        "rules.rs",
        "main.rs",
        "backup.rs",
        "restore.rs",
        "wake.rs",
        "sig.rs",
        "snapshot.rs",
    ] {
        let src = std::fs::read_to_string(format!("{dir}/src/{f}")).unwrap();
        for bad in ["std::process::Command", "Command::new", "tokio::process"] {
            assert!(!src.contains(bad), "{f}: 프로세스 실행 코드({bad})");
        }
        for bad in ["println!(\"{tok", "{token}\"", "tracing::"] {
            assert!(!src.contains(bad), "{f}: 토큰·본문 로그 의심({bad})");
        }
    }
}
