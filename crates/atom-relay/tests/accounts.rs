//! RELAY-ACCOUNTS(E509) 시험 — 계정 = 대문자 한 글자(T 제외, S 서버 전용), 이름 뒷부분은 영소문자로 시작.
//! ① 이름·토론방 id·주제 id가 서로 겹치지 않음(파서) ② 옛 relay.db(토큰 표 계정 제약 A·B·C·S)의 이전 — 줄·해시·폐기·트리거 그대로
//! ③ D 계정 왕복(쓰기·inbox·thread·show·토론방·백업·restore) ④ 옛 A·B·C·S 백업(git 모드 줄)이 그대로 되살아남
//! ⑤ 신원: 계정 넘는 사칭·자가 등록 없음. 임시 폴더는 TempDir.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::forum::{room_ok, topic_ok, RoomNew, RoomPost, TopicNew};
use atom_relay::rules::{acct_broadcast, acct_file, acct_ok, is_sub_name, name_ok};
use atom_relay::{NewMsg, RelayDb, Role};
use relay_testutil::TempDir;
use sha2::{Digest, Sha256};
use std::path::Path;

const T0: i64 = 1_795_921_200_000; // 2026-11-29 12:00 KST
const NOW: i64 = T0 + 2 * 86_400_000;

fn tmp(name: &str) -> TempDir {
    TempDir::new(format!("relay-acct-{name}-{}", std::process::id()))
}

fn msg(fr: &str, to: &[&str], k: &str, t: &str, s: &str) -> NewMsg {
    serde_json::from_value(serde_json::json!({"fr": fr, "to": to, "k": k, "t": t, "s": s})).unwrap()
}

// ---------- ① 파서: 이름·방 id·주제 id ----------

#[test]
fn names_rooms_topics_do_not_collide() {
    // 계정 글자
    for c in ['A', 'B', 'C', 'D', 'S', 'Z'] {
        assert!(acct_ok(c), "{c}");
    }
    for c in ['T', 'a', 'd', '1', '-', '*', 'Ä'] {
        assert!(!acct_ok(c), "{c}");
    }
    // 이름: 받는 것
    for n in [
        "A-main",
        "B-main",
        "C-main",
        "S-server",
        "A-filings",
        "D-main",
        "Z-x",
        "D-c-x8b",
        "C-c-relay-ab3a",
        "D-m2",
    ] {
        assert!(name_ok(n), "{n}");
    }
    // 이름: 거부(계정 T·소문자·두 글자, 뒷부분이 숫자·대문자로 시작, 방 id 꼴)
    for n in [
        "T-main",
        "d-main",
        "DD-main",
        "D-",
        "D-1main",
        "D-Main",
        "D-20261130-01",
        "D-20261130-01-g",
        "D-20261129-0001",
        "A-0",
        "S-1",
        "-main",
        "D_main",
        "D-main ",
        "D-ma in",
    ] {
        assert!(!name_ok(n), "{n}");
    }
    // 하위: 서버(S)·T 계정에는 없다
    assert!(is_sub_name("D-c-x8b") && is_sub_name("Z-c-1"));
    assert!(!is_sub_name("S-c-x") && !is_sub_name("T-c-x") && !is_sub_name("d-c-x"));
    // 받는 쪽 계정 전체 / 계정 파일
    assert_eq!(acct_broadcast("D-*"), Some('D'));
    assert_eq!(acct_broadcast("S-*"), Some('S'));
    for x in ["T-*", "DD-*", "d-*", "*", "D-**", "D*"] {
        assert_eq!(acct_broadcast(x), None, "{x}");
    }
    assert_eq!(acct_file("D.jsonl"), Some('D'));
    for f in [
        "T.jsonl",
        "DD.jsonl",
        "d.jsonl",
        "D.json",
        ".jsonl",
        "D.jsonl.bak",
    ] {
        assert_eq!(acct_file(f), None, "{f}");
    }
    // 방 id(D-YYYYMMDD-NN)·주제 id(T-…)는 어떤 이름과도 같은 모양이 아니다 — 양쪽으로 훑는다
    for day in ["20261129", "20261130", "20991231"] {
        for n in ["01", "02", "99", "100", "123456"] {
            for g in ["", "-g"] {
                let d = format!("D-{day}-{n}{g}");
                assert!(room_ok(&d), "{d}");
                assert!(!name_ok(&d), "방 id가 이름으로 읽힘: {d}");
            }
        }
    }
    for t in ["T-main", "T-relay", "T-0", "T-acc-x"] {
        assert!(topic_ok(t), "{t}");
        assert!(!name_ok(t), "주제 id가 이름으로 읽힘: {t}");
    }
    for n in ["D-main", "D-c-x8b", "A-main", "S-server", "Z-x"] {
        assert!(!room_ok(n) && !topic_ok(n), "이름이 방·주제로 읽힘: {n}");
        // 그 이름의 메시지 id도 방 id가 아니다
        assert!(
            !room_ok(&format!("{n}-20261129-0001")) && !room_ok(&format!("{n}-20261129-0001-g"))
        );
    }
}

// ---------- ② 옛 relay.db 이전 ----------

const OLD_TOKEN_DDL: &str = r#"
CREATE TABLE token(
  hash TEXT PRIMARY KEY,
  acct TEXT NOT NULL CHECK (acct IN ('A','B','C','S')),
  role TEXT NOT NULL CHECK (role IN ('lead','sub','server')),
  label TEXT NOT NULL,
  created_ms INTEGER NOT NULL,
  revoked_ms INTEGER
);
CREATE TRIGGER token_no_del BEFORE DELETE ON token BEGIN SELECT RAISE(ABORT, 'relay: 토큰은 폐기만'); END;
CREATE TRIGGER token_upd_once BEFORE UPDATE ON token
  WHEN OLD.revoked_ms IS NOT NULL OR NEW.revoked_ms IS NULL OR NEW.hash IS NOT OLD.hash OR NEW.acct IS NOT OLD.acct
    OR NEW.role IS NOT OLD.role OR NEW.label IS NOT OLD.label OR NEW.created_ms IS NOT OLD.created_ms
  BEGIN SELECT RAISE(ABORT, 'relay: 토큰은 폐기만'); END;
"#;

fn hash(t: &str) -> String {
    Sha256::digest(t.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn token_sql(p: &Path) -> String {
    rusqlite::Connection::open(p)
        .unwrap()
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'token'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn old_relay_db_token_check_migrates_in_place() {
    let dir = tmp("migrate");
    let p = dir.path().join("relay.db");
    let a_tok = format!("rly_{}", "a1".repeat(32));
    let s_tok = format!("rly_{}", "5e".repeat(32));
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        c.execute_batch(OLD_TOKEN_DDL).unwrap();
        c.execute(
            "INSERT INTO token(hash, acct, role, label, created_ms, revoked_ms) VALUES (?1, 'A', 'lead', 'a-lead', 1, NULL), (?2, 'S', 'server', 'srv', 2, 3)",
            [hash(&a_tok), hash(&s_tok)],
        )
        .unwrap();
        // 옛 제약은 D를 거부했다(이것이 고친 문제)
        assert!(c
            .execute("INSERT INTO token(hash, acct, role, label, created_ms) VALUES ('x', 'D', 'lead', 'd', 1)", [])
            .is_err());
    }
    assert!(token_sql(&p).contains("IN ('A','B','C','S')"));

    let db = RelayDb::open(&p).unwrap();
    let sql = token_sql(&p);
    assert!(
        !sql.contains("IN ('A','B','C','S')") && sql.contains("GLOB '[A-Z]'"),
        "{sql}"
    );
    // 줄·해시·폐기 시각 그대로
    let rows = db.token_list().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0].1.as_str(), rows[0].2.as_str(), rows[0].4, rows[0].5),
        ("A", "lead", 1, None)
    );
    assert_eq!(
        (rows[1].1.as_str(), rows[1].2.as_str(), rows[1].4, rows[1].5),
        ("S", "server", 2, Some(3))
    );
    let a = db.auth(&a_tok).unwrap().expect("옛 A 토큰이 그대로 인증");
    assert_eq!((a.acct, a.role), ('A', Role::Lead));
    assert!(
        db.auth(&s_tok).unwrap().is_none(),
        "폐기된 토큰은 그대로 폐기"
    );
    // 새 계정 D 발급 — 유효한 계정은 명부 기준: 명부에 D 지휘가 없으면 토큰도 없다(자가 등록 없음)
    assert_eq!(
        db.token_new('D', Role::Lead, "d-lead", 10)
            .unwrap_err()
            .code,
        "acct_not_in_roster"
    );
    assert_eq!(
        db.token_new('D', Role::Sub, "d-sub", 10).unwrap_err().code,
        "acct_not_in_roster"
    );
    db.roster_add("D-main", Role::Lead, 9).unwrap();
    db.roster_add("A-main", Role::Lead, 9).unwrap();
    let d_tok = db.token_new('D', Role::Lead, "d-lead", 10).unwrap().0;
    // T·소문자·두 글자는 API와 DB 제약 둘 다 거부
    assert_eq!(db.auth(&d_tok).unwrap().map(|t| t.acct), Some('D'));
    assert_eq!(
        db.token_new('T', Role::Lead, "t", 10).unwrap_err().code,
        "bad_acct"
    );
    assert_eq!(
        db.token_new('d', Role::Lead, "d", 10).unwrap_err().code,
        "bad_acct"
    );
    assert_eq!(
        db.token_new('D', Role::Server, "x", 10).unwrap_err().code,
        "bad_role"
    );
    assert_eq!(
        db.token_new('S', Role::Lead, "x", 10).unwrap_err().code,
        "bad_role"
    );
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        for bad in ["T", "d", "DD", "", "1"] {
            assert!(
                c.execute("INSERT INTO token(hash, acct, role, label, created_ms) VALUES (?1, ?2, 'lead', 'z', 1)", [format!("h{bad}"), bad.to_string()]).is_err(),
                "DB 제약이 {bad:?}를 받음"
            );
        }
        // 트리거도 다시 걸렸다: 지우기·고치기 거부
        assert!(c.execute("DELETE FROM token", []).is_err());
        assert!(c
            .execute("UPDATE token SET label = 'x' WHERE acct = 'A'", [])
            .is_err());
        assert!(c
            .execute("UPDATE token SET acct = 'B' WHERE acct = 'A'", [])
            .is_err());
    }
    // 폐기는 한 번만(트리거 그대로)
    let short = rows[0].0.clone();
    db.token_revoke(&short, 20).unwrap();
    assert!(db.token_revoke(&short, 21).is_err());
    // 다시 열어도 그대로(멱등) — 이미 새 제약
    drop(db);
    let db2 = RelayDb::open(&p).unwrap();
    assert_eq!(db2.token_list().unwrap().len(), 3);
    assert_eq!(token_sql(&p), sql);
    // 메시지 쓰기는 다시 연 DB에서도 D로
    let mut db2 = db2;
    let d = db2.auth(&d_tok).unwrap().unwrap();
    let p1 = db2
        .post(
            &d,
            &msg("D-main", &["A-main"], "note", "ACC", "이전 뒤 첫 줄"),
            T0,
        )
        .unwrap();
    assert_eq!(p1.id, "D-main-20261129-0001");
}

// ---------- ③ D 계정 왕복 + 겹침 + ⑤ 신원 ----------

struct Toks {
    a: atom_relay::Tok,
    d: atom_relay::Tok,
    d_sub: atom_relay::Tok,
}

fn setup(db: &RelayDb) -> Toks {
    for (n, r) in [
        ("A-main", Role::Lead),
        ("C-main", Role::Lead),
        ("D-main", Role::Lead),
        ("S-server", Role::Server),
    ] {
        db.roster_add(n, r, T0).unwrap();
    }
    let a = db.token_new('A', Role::Lead, "a", T0).unwrap().0;
    let d = db.token_new('D', Role::Lead, "d", T0).unwrap().0;
    let ds = db.token_new('D', Role::Sub, "ds", T0).unwrap().0;
    Toks {
        a: db.auth(&a).unwrap().unwrap(),
        d: db.auth(&d).unwrap().unwrap(),
        d_sub: db.auth(&ds).unwrap().unwrap(),
    }
}

#[test]
fn d_account_roundtrip_forum_backup_restore_and_no_spoofing() {
    let dir = tmp("d-roundtrip");
    let p = dir.path().join("relay.db");
    let mut db = RelayDb::open(&p).unwrap();
    let k = setup(&db);

    // 명부: 방 id·주제 id·T·소문자 이름은 들어가지 않는다, 하위 꼴도
    for n in [
        "D-20261129-01",
        "D-20261129-01-g",
        "T-main",
        "T-acc",
        "d-main",
        "DD-main",
        "D-1x",
    ] {
        assert_eq!(
            db.roster_add(n, Role::Lead, T0).unwrap_err().code,
            "bad_name",
            "{n}"
        );
    }
    assert_eq!(
        db.roster_add("D-c-x", Role::Lead, T0).unwrap_err().code,
        "bad_name"
    );
    assert_eq!(
        db.roster_add("D-srv", Role::Server, T0).unwrap_err().code,
        "bad_role"
    );
    assert_eq!(
        db.roster_add("S-ops", Role::Lead, T0).unwrap_err().code,
        "bad_role"
    );

    // 쓰기·받기
    let p1 = db
        .post(
            &k.d,
            &msg("D-main", &["A-main"], "req", "ACC", "D 계정 첫 요청"),
            T0,
        )
        .unwrap();
    assert_eq!(p1.id, "D-main-20261129-0001");
    let p2 = db
        .post(
            &k.d_sub,
            &msg("D-c-x8b", &["D-main"], "rep", "ACC", "D 하위 보고"),
            T0 + 1,
        )
        .unwrap();
    assert_eq!(p2.id, "D-c-x8b-20261129-0001");
    let p3 = db
        .post(
            &k.a,
            &msg("A-main", &["D-*"], "note", "ACC", "D 지휘 전체"),
            T0 + 2,
        )
        .unwrap();
    db.post(
        &k.d_sub,
        &msg("D-c-x8b", &["D-*"], "note", "ACC", "자기 계정 전체"),
        T0 + 3,
    )
    .unwrap();
    let inbox = db.inbox(&k.d, "D-main", 7, T0 + 10).unwrap();
    assert!(
        inbox.iter().any(|l| l.contains(&p2.id)) && inbox.iter().any(|l| l.contains(&p3.id)),
        "{inbox:?}"
    );
    assert!(db
        .inbox(&k.a, "A-main", 7, T0 + 10)
        .unwrap()
        .iter()
        .any(|l| l.contains(&p1.id)));
    assert!(db
        .get_line(&p1.id)
        .unwrap()
        .unwrap()
        .contains(r#""fr":"D-main""#));

    // 신원: 계정 넘는 사칭·역할 넘기·하위의 다른 계정 전체·T 계정 전체
    let e = |r: Result<atom_relay::Posted, atom_relay::RelayErr>| r.unwrap_err().code;
    assert_eq!(
        e(db.post(&k.d, &msg("A-main", &["C-main"], "note", "X", "사칭"), T0)),
        "acct_mismatch"
    );
    assert_eq!(
        e(db.post(&k.a, &msg("D-main", &["C-main"], "note", "X", "사칭"), T0)),
        "acct_mismatch"
    );
    assert_eq!(
        e(db.post(
            &k.d_sub,
            &msg("D-main", &["A-main"], "note", "X", "하위가 지휘로"),
            T0
        )),
        "role_mismatch"
    );
    assert_eq!(
        e(db.post(
            &k.d,
            &msg("D-c-x8b", &["A-main"], "note", "X", "지휘가 하위로"),
            T0
        )),
        "role_mismatch"
    );
    assert_eq!(
        e(db.post(
            &k.d_sub,
            &msg("D-c-x8b", &["A-*"], "note", "X", "남의 계정 전체"),
            T0
        )),
        "broadcast_forbidden"
    );
    assert!(db
        .post(&k.a, &msg("A-main", &["T-*"], "note", "X", "T 전체"), T0)
        .is_err());
    assert!(db
        .post(
            &k.a,
            &msg("A-main", &["Z-main"], "note", "X", "명부에 없음"),
            T0
        )
        .is_err());
    // 유효한 계정은 명부 기준: 명부에 지휘가 없는 계정 Q의 하위 이름·계정 전체는 받는 쪽이 아니다(이름 꼴은 맞아도)
    assert!(
        db.role_of("Q-c-x").unwrap().is_none() && db.role_of("D-c-x").unwrap() == Some(Role::Sub)
    );
    assert_eq!(
        e(db.post(
            &k.a,
            &msg("A-main", &["Q-c-x"], "note", "X", "명부 없는 계정 하위"),
            T0
        )),
        "bad_to"
    );
    assert_eq!(
        e(db.post(
            &k.a,
            &msg("A-main", &["Q-*"], "note", "X", "명부 없는 계정 전체"),
            T0
        )),
        "bad_to"
    );
    assert_eq!(
        db.token_new('Q', Role::Sub, "q", T0).unwrap_err().code,
        "acct_not_in_roster"
    );
    // 방 id 꼴은 이름이 아니다: 보낸 이름·받는 쪽 모두 거부
    assert_eq!(
        e(db.post(
            &k.d,
            &msg("D-20261129-01", &["A-main"], "note", "X", "방 id로"),
            T0
        )),
        "bad_name"
    );
    assert!(db
        .post(
            &k.a,
            &msg("A-main", &["D-20261129-01"], "note", "X", "방 id에게"),
            T0
        )
        .is_err());

    // 토론방: D-main·D 하위가 초대된 방. 방 id·thread·show가 이름과 헷갈리지 않는다
    db.topic_new(
        &k.a,
        &serde_json::from_value::<TopicNew>(
            serde_json::json!({"fr": "A-main", "id": "T-acc", "s": "계정 넓힘"}),
        )
        .unwrap(),
        T0 + 20,
    )
    .unwrap();
    let room = db
        .room_new(
            &k.a,
            &serde_json::from_value::<RoomNew>(serde_json::json!({
                "fr": "A-main", "q": "D 계정 방?", "goal": "겹침 확인", "who": ["D-main", "D-c-x8b"], "topic": "T-acc"
            }))
            .unwrap(),
            T0 + 21,
        )
        .unwrap()
        .id;
    assert_eq!(room, "D-20261129-01");
    assert!(room_ok(&room) && !name_ok(&room));
    db.room_post(
        &k.d,
        &room,
        &serde_json::from_value::<RoomPost>(
            serde_json::json!({"fr": "D-main", "k": "q", "s": "겹치지 않나?"}),
        )
        .unwrap(),
        T0 + 22,
    )
    .unwrap();
    let th = db.thread(&room).unwrap();
    assert!(
        !th.is_empty() && th.iter().all(|l| l.contains(&format!(r#""t":"{room}""#))),
        "{th:?}"
    );
    assert!(
        db.thread("D-main").unwrap().is_empty(),
        "이름은 주제(thread)가 아니다"
    );
    assert!(
        db.get_line(&room).unwrap().is_none(),
        "방 id는 메시지 id가 아니다"
    );
    let files = db.forum_files(atom_relay::View::Backup).unwrap();
    assert!(
        files
            .iter()
            .any(|(f, b)| f == &format!("forum/{room}/posts.jsonl")
                && b.contains(r#""fr":"D-main""#)),
        "{files:?}"
    );

    // 백업: msgs/<날짜>/D.jsonl
    let bk = dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    db.backup_export(&bk).unwrap();
    let dfile = std::fs::read_to_string(bk.join("msgs/2026-11-29/D.jsonl")).unwrap();
    assert!(dfile.contains(&p1.id) && dfile.contains(&p2.id), "{dfile}");
    assert!(
        !dfile.contains(r#""fr":"A-main""#),
        "계정 파일은 보낸 계정만"
    );

    // restore: 새 DB(명부 먼저)로 같은 줄
    let p2db = dir.path().join("restored.db");
    let mut db2 = RelayDb::open(&p2db).unwrap();
    setup(&db2);
    let r = db2.restore_from(&bk, NOW, true).unwrap();
    assert_eq!((r.ignored, r.same), (0, 0), "{r:?}");
    let n_src: i64 = rusqlite::Connection::open(&p)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM msg", [], |r| r.get(0))
        .unwrap();
    assert_eq!(r.lines as i64, n_src, "줄 전부(작업 4 + 초대 note) {r:?}");
    assert_eq!(db2.get_line(&p1.id).unwrap(), db.get_line(&p1.id).unwrap());

    // restore 겹침·위조: T.jsonl·두 글자 파일은 배치 밖(건너뜀), D.jsonl 안의 방 id 꼴 이름 줄은 전체 거부
    let bk3 = dir.path().join("bk3");
    std::fs::create_dir_all(bk3.join("msgs/2026-11-29")).unwrap();
    let gl = |id: &str, fr: &str| {
        format!(
            r#"{{"id":"{id}","ts":{},"fr":"{fr}","to":["A-main"],"k":"note","t":"X","s":"git 줄"}}"#,
            T0 + 100
        )
    };
    std::fs::write(
        bk3.join("msgs/2026-11-29/T.jsonl"),
        gl("T-main-20261129-0001-g", "T-main") + "\n",
    )
    .unwrap();
    std::fs::write(
        bk3.join("msgs/2026-11-29/DD.jsonl"),
        gl("DD-main-20261129-0001-g", "DD-main") + "\n",
    )
    .unwrap();
    std::fs::write(
        bk3.join("msgs/2026-11-29/D.jsonl"),
        gl("D-main-20261129-0009-g", "D-main") + "\n",
    )
    .unwrap();
    let r3 = db2.restore_from(&bk3, NOW, false).unwrap();
    assert_eq!((r3.lines, r3.ignored), (1, 2), "{r3:?}");
    let bk4 = dir.path().join("bk4");
    std::fs::create_dir_all(bk4.join("msgs/2026-11-29")).unwrap();
    std::fs::write(
        bk4.join("msgs/2026-11-29/D.jsonl"),
        gl("D-main-20261129-0010-g", "D-main")
            + "\n"
            + &gl("D-20261129-01-20261129-0001-g", "D-20261129-01")
            + "\n",
    )
    .unwrap();
    let before: i64 = rusqlite::Connection::open(&p2db)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM msg", [], |r| r.get(0))
        .unwrap();
    assert!(
        db2.restore_from(&bk4, NOW, false).is_err(),
        "방 id 꼴 이름 줄"
    );
    let after: i64 = rusqlite::Connection::open(&p2db)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM msg", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before, after, "하나라도 어긋나면 아무것도 쓰지 않는다");
    // 대상 DB 명부에 없는 계정의 하위 줄(Q.jsonl의 Q-c-x)도 거부 — 백업의 이름 꼴만으로 계정이 생기지 않는다
    let bkq = dir.path().join("bkq");
    std::fs::create_dir_all(bkq.join("msgs/2026-11-29")).unwrap();
    std::fs::write(
        bkq.join("msgs/2026-11-29/Q.jsonl"),
        gl("Q-c-x-20261129-0001-g", "Q-c-x") + "\n",
    )
    .unwrap();
    assert!(
        db2.restore_from(&bkq, NOW, false).is_err(),
        "명부 없는 계정 하위"
    );
    // 다른 계정 파일에 D 줄(계정↔파일 어긋남)도 거부
    let bk5 = dir.path().join("bk5");
    std::fs::create_dir_all(bk5.join("msgs/2026-11-29")).unwrap();
    std::fs::write(
        bk5.join("msgs/2026-11-29/A.jsonl"),
        gl("D-main-20261129-0011-g", "D-main") + "\n",
    )
    .unwrap();
    assert!(db2.restore_from(&bk5, NOW, false).is_err());
}

// ---------- ④ 옛 A·B·C·S 백업 호환 ----------

#[test]
fn old_abcs_backup_restores_unchanged() {
    let dir = tmp("old-backup");
    let bk = dir.path().join("bk");
    let day = bk.join("msgs/2026-11-29");
    std::fs::create_dir_all(&day).unwrap();
    // relay 브랜치의 실제 줄 꼴(git 모드 — 지휘·하위·답)
    let a = r#"{"id":"A-main-20261129-0031-g","ts":1795947000000,"fr":"A-main","to":["B-main"],"k":"req","t":"RELAY","s":"Relay 사용 시작 요청"}"#;
    let b = r#"{"id":"B-main-20261129-0001-g","ts":1795947915945,"fr":"B-main","to":["A-main"],"k":"done","t":"RELAY","re":"A-main-20261129-0031-g","s":"복귀·수신 확인"}"#;
    let c = r#"{"id":"C-c-ab1-20261129-0001-g","ts":1795939355894,"fr":"C-c-ab1","to":["C-main","A-main"],"k":"rep","t":"AB1","s":"Relay git 모드 병합","ref":["pr:1821","sha:03fb935"]}"#;
    std::fs::write(day.join("A.jsonl"), format!("{a}\n")).unwrap();
    std::fs::write(day.join("B.jsonl"), format!("{b}\n")).unwrap();
    std::fs::write(day.join("C.jsonl"), format!("{c}\n")).unwrap();
    let p = dir.path().join("relay.db");
    let mut db = RelayDb::open(&p).unwrap();
    for (n, r) in [
        ("A-main", Role::Lead),
        ("B-main", Role::Lead),
        ("C-main", Role::Lead),
        ("S-server", Role::Server),
    ] {
        db.roster_add(n, r, T0).unwrap();
    }
    let r = db.restore_from(&bk, NOW, false).unwrap();
    assert_eq!((r.lines, r.ignored, r.skipped_server), (3, 0, 0), "{r:?}");
    for (id, line) in [
        ("A-main-20261129-0031-g", a),
        ("B-main-20261129-0001-g", b),
        ("C-c-ab1-20261129-0001-g", c),
    ] {
        assert_eq!(
            db.get_line(id).unwrap().as_deref(),
            Some(line),
            "줄이 바이트까지 같다"
        );
    }
    // 다시 내보내면 같은 배치(A·B·C 파일)
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    db.backup_export(&out).unwrap();
    for f in ["A", "B", "C"] {
        assert_eq!(
            std::fs::read_to_string(out.join(format!("msgs/2026-11-29/{f}.jsonl"))).unwrap(),
            std::fs::read_to_string(day.join(format!("{f}.jsonl"))).unwrap()
        );
    }
}
