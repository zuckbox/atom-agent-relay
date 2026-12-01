//! RELAY-VIEW — 관리자용 읽기 전용 스냅숏(`atom-relay snapshot`): 토큰 표 제외·내용 같음·원자 교체·쓰기 중 일관·실패 시 옛 파일 보존.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::snapshot::{snapshot, KEEP};
use atom_relay::{NewMsg, RelayDb, Role};
use relay_testutil::TempDir;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const T0: i64 = 1_795_921_200_000;

fn msg(k: &str, s: &str, att: Option<&str>) -> NewMsg {
    NewMsg { fr: "A-main".into(), to: vec!["C-main".into()], k: k.into(), t: "RV".into(), s: s.into(), att: att.map(String::from), ..Default::default() }
}

/// 표본 relay.db(+ 토큰 하나 — 평문과 해시 앞부분을 돌려준다).
fn seed(path: &Path) -> (RelayDb, atom_relay::Tok, String) {
    let mut db = RelayDb::open(path).unwrap();
    db.roster_add("A-main", Role::Lead, T0).unwrap();
    db.roster_add("C-main", Role::Lead, T0).unwrap();
    let (plain, _) = db.token_new('A', Role::Lead, "t", T0).unwrap();
    let tok = db.auth(&plain).unwrap().unwrap();
    db.post(&tok, &msg("note", "하나", None), T0 + 1).unwrap();
    db.post(&tok, &msg("note", "둘", Some("첨부 본문\n")), T0 + 2).unwrap();
    db.backup_mark(T0 + 3, true, Some(1), "ok").unwrap();
    let hash: String = ro(path).query_row("SELECT hash FROM token LIMIT 1", [], |r| r.get(0)).unwrap();
    (db, tok, hash)
}

fn ro(p: &Path) -> Connection {
    Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW).unwrap()
}

fn tables(c: &Connection) -> Vec<String> {
    let mut st = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY name").unwrap();
    st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
}

#[test]
fn only_view_tables_and_no_token_hash_anywhere_in_file() {
    let d = TempDir::new("relay-view-tables");
    let src = d.path().join("relay.db");
    let (_db, _tok, hash) = seed(&src);
    let out = d.path().join("view/relay.db");
    std::fs::create_dir_all(out.parent().unwrap()).unwrap();
    let rep = snapshot(&src, &out).unwrap();
    assert_eq!((rep.msgs, rep.atts), (2, 1));
    let c = ro(&out);
    let mut want: Vec<String> = KEEP.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(tables(&c), want, "스냅숏 표 = 화면이 읽는 표뿐(token·audit·restored·토론방 없음)");
    // 표만이 아니라 파일 바이트 어디에도(빈 페이지 포함) 토큰 해시가 없다.
    let raw = std::fs::read(&out).unwrap();
    assert!(!raw.windows(hash.len()).any(|w| w == hash.as_bytes()), "스냅숏 파일에 토큰 해시");
    // 원본에는 있다(시험이 맞는 것을 찾고 있다는 증거).
    let src_all: Vec<u8> = ["", "-wal"].iter().flat_map(|e| std::fs::read(format!("{}{e}", src.display())).unwrap_or_default()).collect();
    assert!(src_all.windows(hash.len()).any(|w| w == hash.as_bytes()), "원본에 해시가 없다 — 시험이 무의미");
    // 내용 같음 + 읽기 전용 열기에 맞는 저널 방식(DELETE) + 곁 파일 없음 + 추가 전용 트리거 등은 옮기지 않음.
    let src_c = ro(&src);
    for t in ["msg", "att", "roster", "backup_run"] {
        let q = format!("SELECT count(*) FROM {t}");
        assert_eq!(c.query_row(&q, [], |r| r.get::<_, i64>(0)).unwrap(), src_c.query_row(&q, [], |r| r.get::<_, i64>(0)).unwrap(), "{t}");
    }
    let line = |c: &Connection| c.query_row("SELECT group_concat(line, '|') FROM (SELECT line FROM msg ORDER BY seq)", [], |r| r.get::<_, String>(0)).unwrap();
    assert_eq!(line(&c), line(&src_c));
    let jm: String = c.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(jm, "delete");
    assert!(!out.with_extension("db-wal").exists() && !out.with_extension("db-shm").exists());
    let names: Vec<_> = std::fs::read_dir(out.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, vec!["relay.db".to_string()], "임시 파일 남음: {names:?}");
}

#[test]
fn fails_cleanly_and_keeps_old_snapshot() {
    let d = TempDir::new("relay-view-fail");
    let out = d.path().join("relay.db");
    let src = d.path().join("src.db");
    let (_db, _t, _h) = seed(&src);
    snapshot(&src, &out).unwrap();
    let before = std::fs::read(&out).unwrap();
    // 다른 DB(relay.db 모양 아님)·없는 파일은 실패하고 옛 스냅숏·폴더를 건드리지 않는다.
    let other = d.path().join("other.db");
    Connection::open(&other).unwrap().execute_batch("CREATE TABLE x(a)").unwrap();
    assert_eq!(snapshot(&other, &out).unwrap_err().code, "not_relay_db");
    assert_eq!(snapshot(&d.path().join("none.db"), &out).unwrap_err().code, "no_db");
    assert_eq!(std::fs::read(&out).unwrap(), before);
    let mut names: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert!(names.iter().all(|n| !n.contains(".tmp-")), "임시 파일 남음: {names:?}");
    // 링크 원본은 거부.
    #[cfg(unix)]
    {
        let ln = d.path().join("ln.db");
        std::os::unix::fs::symlink(&src, &ln).unwrap();
        assert_eq!(snapshot(&ln, &out).unwrap_err().code, "no_db");
    }
}

/// 쓰는 쪽이 계속 줄(+첨부)을 넣는 동안 스냅숏을 반복하고, 읽는 쪽이 계속 열어 본다 —
/// 읽는 쪽은 열기·조회 실패(반쪽 파일)가 없고, 모든 스냅숏은 표들이 같은 시점(순번 빈틈 없음·첨부 짝 맞음)이다.
#[test]
fn atomic_replace_and_consistent_while_source_is_written() {
    let d = TempDir::new("relay-view-live");
    let src = d.path().join("relay.db");
    let (mut db, tok, _h) = seed(&src);
    let out = d.path().join("view.db");
    snapshot(&src, &out).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            let mut i = 0i64;
            while !stop.load(Ordering::Relaxed) && i < 400 {
                i += 1;
                let att = (i % 2 == 0).then(|| format!("본문 {i}\n"));
                db.post(&tok, &msg("note", &format!("줄 {i}"), att.as_deref()), T0 + 10 + i).unwrap();
            }
        })
    };
    let reader = {
        let (stop, out) = (stop.clone(), out.clone());
        std::thread::spawn(move || {
            let mut last = 0i64;
            let mut n = 0;
            while !stop.load(Ordering::Relaxed) {
                let c = ro(&out); // 반쪽 파일이면 여기서 실패
                let (cnt, mx, atts, orphan): (i64, i64, i64, i64) = c
                    .query_row(
                        "SELECT (SELECT count(*) FROM msg), (SELECT max(seq) FROM msg), (SELECT count(*) FROM att), \
                         (SELECT count(*) FROM att WHERE id NOT IN (SELECT id FROM msg))",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .unwrap();
                assert_eq!(cnt, mx, "순번 빈틈(시점이 섞임)");
                assert_eq!(orphan, 0, "짝 없는 첨부");
                assert!(atts <= cnt && cnt >= last, "되감김");
                last = cnt;
                n += 1;
            }
            n
        })
    };
    for _ in 0..40 {
        let rep = snapshot(&src, &out).unwrap();
        assert!(rep.msgs >= 2);
    }
    writer.join().unwrap();
    stop.store(true, Ordering::Relaxed);
    assert!(reader.join().unwrap() > 0);
    // 마지막 스냅숏 = 원본 전부(쓰기가 끝난 뒤).
    snapshot(&src, &out).unwrap();
    assert_eq!(ro(&out).query_row("SELECT count(*) FROM msg", [], |r| r.get::<_, i64>(0)).unwrap(), ro(&src).query_row("SELECT count(*) FROM msg", [], |r| r.get::<_, i64>(0)).unwrap());
}
