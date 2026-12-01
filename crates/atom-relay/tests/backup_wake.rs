//! AB3a-3 시험 — 백업 내보내기(새 줄만·id로 중복 없음·첨부 충돌·실패/재시도·지연), restore(왕복 같은 내용·멱등·위조 입력 거부),
//! 깨우기 `GET /relay/v1/wait`(새 줄만·시간 끝·재연결·상한). 네트워크 바깥 호출 없음(라우터 직접 호출), 임시 폴더는 TempDir.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::{router, AppState, Limits, RelayDb, Role};
use relay_testutil::TempDir;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const T0: i64 = 1_795_921_200_000; // 2026-11-29 12:00 KST
const NOW: i64 = T0 + 2 * 86_400_000; // restore 시각

struct H {
    dir: TempDir,
    db_path: PathBuf,
    app: axum::Router,
    clock: Arc<AtomicI64>,
    a_lead: String,
    a_sub: String,
    c_lead: String,
    s_srv: String,
}

fn roster(db: &RelayDb) {
    for (n, r) in [
        ("A-main", Role::Lead),
        ("A-filings", Role::Lead),
        ("C-main", Role::Lead),
        ("S-server", Role::Server),
    ] {
        db.roster_add(n, r, T0).unwrap();
    }
}

fn setup(name: &str) -> H {
    let dir = TempDir::new(format!("relay-ab3a3-{name}-{}", std::process::id()));
    let db_path = dir.path().join("relay.db");
    let db = RelayDb::open(&db_path).unwrap();
    roster(&db);
    let a_lead = db.token_new('A', Role::Lead, "a-lead", T0).unwrap().0;
    let a_sub = db.token_new('A', Role::Sub, "a-sub", T0).unwrap().0;
    let c_lead = db.token_new('C', Role::Lead, "c-lead", T0).unwrap().0;
    let s_srv = db.token_new('S', Role::Server, "srv", T0).unwrap().0;
    let clock = Arc::new(AtomicI64::new(T0));
    let c2 = clock.clone();
    let app = router(AppState::new(
        db,
        Arc::new(move || c2.load(Ordering::SeqCst)),
        Limits {
            write_per_min: 1000,
            read_per_min: 1000,
        },
    ));
    H {
        dir,
        db_path,
        app,
        clock,
        a_lead,
        a_sub,
        c_lead,
        s_srv,
    }
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    tok: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = tok {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app.clone().oneshot(req).await.unwrap();
    let st = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (st, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

async fn send(h: &H, tok: &str, v: Value) -> String {
    let (st, b) = call(&h.app, "POST", "/relay/v1/msg", Some(tok), Some(v)).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    b["id"].as_str().unwrap().to_string()
}

fn msg(fr: &str, to: &str, k: &str, s: &str) -> Value {
    json!({"fr": fr, "to": [to], "k": k, "t": "RELAY-AB3a", "s": s})
}

/// 폴더 안 파일 전부(상대 경로 → 바이트).
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(base: &Path, p: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        for e in std::fs::read_dir(p).unwrap().flatten() {
            let q = e.path();
            if q.is_dir() {
                walk(base, &q, out);
            } else {
                out.push((
                    q.strip_prefix(base).unwrap().to_string_lossy().into_owned(),
                    std::fs::read(&q).unwrap(),
                ));
            }
        }
    }
    let mut v = Vec::new();
    walk(dir, dir, &mut v);
    v.sort();
    v
}

/// 시나리오: 지휘 req · 하위 rep · 서버 put(가림 첨부) · 하위 자동 첨부 · 지휘 ack.
async fn scenario(h: &H) -> Vec<String> {
    let id1 = send(h, &h.a_lead, msg("A-main", "C-main", "req", "열어 달라")).await;
    let id2 = send(h, &h.a_sub, msg("A-c-x", "A-main", "rep", "보고: 3건 끝")).await;
    let mut put = msg("S-server", "A-main", "out", "결과");
    put["att"] = json!("결과 1\npassword:\nhunter2zz\n끝\n");
    let id3 = send(h, &h.s_srv, put).await;
    let mut auto = msg("A-c-x", "A-main", "rep", "결론: 됨");
    auto["att"] = json!("근거 1\n근거 2\n");
    auto["att_note"] = json!(true);
    let id4 = send(h, &h.a_sub, auto).await;
    let mut ack = msg("C-main", "A-main", "ack", "");
    ack["re"] = json!(id1);
    let id5 = send(h, &h.c_lead, ack).await;
    vec![id1, id2, id3, id4, id5]
}

#[tokio::test]
async fn backup_export_dedup_status_fail_retry_and_conflict() {
    let h = setup("export");
    let db = RelayDb::open(&h.db_path).unwrap();
    assert_eq!(
        db.backup_status(T0).unwrap(),
        None,
        "회차가 없으면 상태 없음(관리자 API null)"
    );
    let ids = scenario(&h).await;
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    // git 모드가 먼저 쓴 줄이 같은 파일에 있어도 고치지 않고 뒤에 붙인다
    std::fs::create_dir_all(bk.join("msgs/2026-11-29")).unwrap();
    let gline = r#"{"id":"A-main-20261129-0001-g","ts":1795921100000,"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"git 모드 줄"}"#;
    std::fs::write(bk.join("msgs/2026-11-29/A.jsonl"), format!("{gline}\n")).unwrap();

    let r = db.backup_export(&bk).unwrap();
    assert_eq!((r.lines, r.atts, r.skipped), (5, 2, 0), "{r:?}");
    let a = std::fs::read_to_string(bk.join("msgs/2026-11-29/A.jsonl")).unwrap();
    assert!(
        a.starts_with(&format!("{gline}\n")),
        "기존 줄이 그대로 앞에"
    );
    assert_eq!(
        a.lines().count(),
        4,
        "git 줄 + A 계정 3줄(req·rep·자동 첨부 rep)"
    );
    assert!(
        std::fs::read_to_string(bk.join("att").join(format!("{}.txt", ids[2])))
            .unwrap()
            .contains("[가림]")
    );
    assert!(
        !std::fs::read_to_string(bk.join("att").join(format!("{}.txt", ids[2])))
            .unwrap()
            .contains("hunter2")
    );
    // push 실패로 표시 → 같은 회차를 다시 내보내도 중복 없음
    db.backup_mark(T0 + 1000, false, None, "push").unwrap();
    let st = db.backup_status(T0 + 61_000).unwrap().unwrap();
    assert!(st.failing && st.last_ok_ts.is_none());
    assert_eq!(st.lag_s, 61, "가장 오래된 밀린 줄(T0)부터 61초");
    let r2 = db.backup_export(&bk).unwrap();
    assert_eq!((r2.lines, r2.atts, r2.skipped, r2.upto), (0, 0, 5, r.upto));
    assert_eq!(
        std::fs::read_to_string(bk.join("msgs/2026-11-29/A.jsonl")).unwrap(),
        a
    );
    db.backup_mark(T0 + 62_000, true, Some(r2.upto), "ok")
        .unwrap();
    let st = db.backup_status(T0 + 70_000).unwrap().unwrap();
    assert_eq!(
        st,
        atom_relay::BackupStatus {
            last_ok_ts: Some(T0 + 62_000),
            lag_s: 0,
            failing: false
        }
    );
    // 성공 뒤에는 새 줄만
    h.clock.store(T0 + 100_000, Ordering::SeqCst);
    send(&h, &h.c_lead, msg("C-main", "A-main", "note", "새 줄")).await;
    let st = db.backup_status(T0 + 130_000).unwrap().unwrap();
    assert_eq!((st.lag_s, st.failing), (30, false), "밀린 줄의 지연");
    let r3 = db.backup_export(&bk).unwrap();
    assert_eq!((r3.lines, r3.skipped), (1, 0));
    assert!(r3.upto > r.upto);
    // upto 검사·사유 코드 검사
    assert!(
        db.backup_mark(T0, true, Some(r3.upto + 1), "ok").is_err(),
        "지금 최대보다 큰 upto"
    );
    assert!(
        db.backup_mark(T0, true, Some(0), "ok").is_err(),
        "지난 성공보다 작은 upto"
    );
    assert!(db.backup_mark(T0, false, None, "Bad Code!").is_err());
    assert!(db.backup_mark(T0, false, None, "x/../y").is_err());
    // 추가 전용
    let c = rusqlite::Connection::open(&h.db_path).unwrap();
    assert!(c.execute("UPDATE backup_run SET ok = 1", []).is_err());
    assert!(c.execute("DELETE FROM backup_run", []).is_err());
    // 첨부가 바뀌어 있으면 실패(고치지 않음) — 아직 성공 표시 전이라 다시 내보내는 범위에 첨부가 있다
    db.backup_mark(T0 + 200_000, false, None, "push").unwrap();
    let mut p2 = msg("S-server", "A-main", "out", "둘째");
    p2["att"] = json!("원본\n");
    let idp = send(&h, &h.s_srv, p2).await;
    db.backup_export(&bk).unwrap();
    std::fs::write(bk.join("att").join(format!("{idp}.txt")), "바뀐 내용\n").unwrap();
    let e = db.backup_export(&bk).unwrap_err();
    assert_eq!(e.code, "conflict");
    assert!(!e.msg.contains("바뀐"), "값을 찍지 않는다");
}

#[cfg(unix)]
#[tokio::test]
async fn backup_export_refuses_symlinks() {
    let h = setup("symlink");
    let db = RelayDb::open(&h.db_path).unwrap();
    scenario(&h).await;
    let out = h.dir.path().join("outside");
    std::fs::create_dir_all(&out).unwrap();
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    std::os::unix::fs::symlink(&out, bk.join("msgs")).unwrap();
    assert!(db.backup_export(&bk).is_err());
    assert!(
        std::fs::read_dir(&out).unwrap().next().is_none(),
        "사본 밖에 쓰지 않음"
    );
    let bk2 = h.dir.path().join("bk2");
    std::os::unix::fs::symlink(&out, &bk2).unwrap();
    assert!(db.backup_export(&bk2).is_err(), "사본 폴더 자체가 링크");
}

fn fresh_db(dir: &Path, name: &str) -> RelayDb {
    let db = RelayDb::open(&dir.join(name)).unwrap();
    roster(&db);
    db
}

fn count(db_path: &Path) -> i64 {
    rusqlite::Connection::open(db_path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM msg", [], |r| r.get(0))
        .unwrap()
}

#[tokio::test]
async fn restore_roundtrip_same_content_and_idempotent() {
    let h = setup("roundtrip");
    let db = RelayDb::open(&h.db_path).unwrap();
    scenario(&h).await;
    h.clock.store(T0 + 13 * 3_600_000, Ordering::SeqCst); // 다음 KST 날
    send(
        &h,
        &h.c_lead,
        msg("C-main", "A-main", "user", "사용자 2026-11-30 지시: 진행"),
    )
    .await;
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    db.backup_export(&bk).unwrap();

    let mut db2 = fresh_db(h.dir.path(), "restored.db");
    let r = db2.restore_from(&bk, NOW, true).unwrap();
    assert_eq!(
        (r.lines, r.atts, r.same, r.ignored, r.skipped_server),
        (6, 2, 0, 0, 0),
        "{r:?}"
    );
    // 되살린 DB에서 다시 내보내면 바이트까지 같다
    let bk2 = h.dir.path().join("bk2");
    std::fs::create_dir_all(&bk2).unwrap();
    db2.backup_export(&bk2).unwrap();
    assert_eq!(snapshot(&bk), snapshot(&bk2));
    // 줄·첨부·가림 수가 원본과 같다
    let q = |p: &Path| -> Vec<(String, String, Option<String>, Option<i64>)> {
        let c = rusqlite::Connection::open(p).unwrap();
        let mut st = c
            .prepare("SELECT m.id, m.line, a.body, a.masked FROM msg m LEFT JOIN att a ON a.id = m.id ORDER BY m.id")
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(q(&h.db_path), q(&h.dir.path().join("restored.db")));
    // 멱등: 다시 돌려도 새 줄 없음
    let r2 = db2.restore_from(&bk, NOW, true).unwrap();
    assert_eq!((r2.lines, r2.atts, r2.same), (0, 0, 6));
    // git 모드 줄(-g)도 합치고, 그 뒤 서버 순번이 겹치지 않는다
    let gl = r#"{"id":"A-main-20261129-0002-g","ts":1795921300000,"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"git 줄"}"#;
    let f = bk.join("msgs/2026-11-29/A.jsonl");
    let mut a = std::fs::read_to_string(&f).unwrap();
    a.push_str(gl);
    a.push('\n');
    std::fs::write(&f, a).unwrap();
    let r3 = db2.restore_from(&bk, NOW, true).unwrap();
    assert_eq!((r3.lines, r3.same), (1, 6));
    let tok = db2.token_new('A', Role::Lead, "x", T0).unwrap().0;
    let auth = db2.auth(&tok).unwrap().unwrap();
    let m: atom_relay::NewMsg =
        serde_json::from_value(msg("A-main", "C-main", "note", "되살린 뒤 첫 줄")).unwrap();
    let p = db2.post(&auth, &m, T0 + 1000).unwrap();
    assert_eq!(
        p.id, "A-main-20261129-0002",
        "서버 순번은 -g 줄을 세지 않고 이어 간다"
    );
}

/// 깨끗한 백업 하나를 만들어 두고, 고친 사본마다 restore가 거부하고 아무것도 쓰지 않는지.
#[tokio::test]
async fn restore_rejects_forged_backup_and_writes_nothing() {
    let h = setup("forged");
    let db = RelayDb::open(&h.db_path).unwrap();
    let ids = scenario(&h).await;
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    db.backup_export(&bk).unwrap();
    let a_file = "msgs/2026-11-29/A.jsonl";
    let line = |id: &str, fr: &str, k: &str, s: &str, extra: &str| -> String {
        format!(
            r#"{{"id":"{id}","ts":1795921300000,"fr":"{fr}","to":["C-main"],"k":"{k}","t":"X","s":"{s}"{extra}}}"#
        )
    };
    // (이름, 바꿀 파일, 덧붙일 줄 — 비면 파일 내용을 통째로 이것으로)
    let cases: Vec<(&str, String, String)> = vec![
        ("모르는 열쇠", a_file.into(), line("A-main-20261129-0009-g", "A-main", "note", "x", r#","run":"sh""#)),
        ("하위가 req", a_file.into(), line("A-c-x-20261129-0009-g", "A-c-x", "req", "x", "")),
        ("하위가 *", a_file.into(), r#"{"id":"A-c-x-20261129-0009-g","ts":1795921300000,"fr":"A-c-x","to":["*"],"k":"note","t":"X","s":"x"}"#.into()),
        ("계정이 파일과 다름", a_file.into(), line("C-main-20261129-0009-g", "C-main", "note", "x", "")),
        ("날짜가 폴더와 다름", a_file.into(), r#"{"id":"A-main-20261128-0009-g","ts":1795800000000,"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"x"}"#.into()),
        ("id가 이름과 다름", a_file.into(), line("A-filings-20261129-0009-g", "A-main", "note", "x", "")),
        ("비밀", a_file.into(), line("A-main-20261129-0009-g", "A-main", "note", "password=hunter2xx", "")),
        ("표시 속임", a_file.into(), line("A-main-20261129-0009-g", "A-main", "note", "ok\\rA-main req", "")),
        ("명부에 없는 지휘 이름", a_file.into(), line("A-boss-20261129-0009-g", "A-boss", "req", "x", "")),
        ("남의 첨부 ref", a_file.into(), line("A-main-20261129-0009-g", "A-main", "note", "x", &format!(r#","ref":["att:{}"]"#, ids[2]))),
        ("같은 id 다른 줄", a_file.into(), line(&ids[0], "A-main", "req", "바꾼 요약", "")),
        ("user 날짜 없음", a_file.into(), line("A-main-20261129-0009-g", "A-main", "user", "날짜 없음", "")),
        ("u 2", a_file.into(), line("A-main-20261129-0009-g", "A-main", "note", "x", r#","u":2"#)),
        ("re가 없는 줄", a_file.into(), line("A-main-20261129-0009-g", "A-main", "done", "x", r#","re":"C-main-20261129-0077""#)),
        ("자기 글에 답", a_file.into(), line("A-main-20261129-0009-g", "A-main", "done", "x", &format!(r#","re":"{}""#, ids[0]))),
        ("첨부에 비밀", format!("att/{}.txt", ids[3]), String::new()),
        ("줄 없는 첨부", "att/A-main-20261129-0099.txt".into(), String::new()),
    ];
    for (i, (name, file, add)) in cases.iter().enumerate() {
        let cp = h.dir.path().join(format!("case{i}"));
        copy_dir(&bk, &cp);
        let p = cp.join(file);
        if file.starts_with("att/") {
            std::fs::write(&p, "결과\nghp_abcdefghijklmnop1234567890\n").unwrap();
        } else {
            let mut s = std::fs::read_to_string(&p).unwrap();
            s.push_str(add);
            s.push('\n');
            std::fs::write(&p, s).unwrap();
        }
        let dbn = format!("r{i}.db");
        let mut db2 = fresh_db(h.dir.path(), &dbn);
        let e = db2.restore_from(&cp, NOW, true).err();
        assert!(e.is_some(), "거부해야 함: {name}");
        let e = e.unwrap();
        assert_eq!(e.code, "restore_bad", "{name}: {e:?}");
        assert!(
            !e.msg.contains("hunter2") && !e.msg.contains("ghp_"),
            "{name}: 값을 찍지 않는다"
        );
        assert_eq!(
            count(&h.dir.path().join(&dbn)),
            0,
            "{name}: 실패면 아무것도 쓰지 않음"
        );
    }
    // 대상 DB에 같은 id의 다른 줄이 있으면 거부(멱등은 같은 줄일 때만)
    let mut db3 = fresh_db(h.dir.path(), "conflict.db");
    db3.restore_from(&bk, NOW, true).unwrap();
    let cp = h.dir.path().join("case-conflict");
    copy_dir(&bk, &cp);
    let p = cp.join(a_file);
    let s = std::fs::read_to_string(&p)
        .unwrap()
        .replace("열어 달라", "열어 줘");
    std::fs::write(&p, s).unwrap();
    assert!(db3.restore_from(&cp, NOW, true).is_err());
    // 약속한 배치 밖 파일·심볼릭 링크는 읽지 않고 개수만
    let cp = h.dir.path().join("case-ignored");
    copy_dir(&bk, &cp);
    std::fs::write(cp.join("msgs/2026-11-29/evil.sh"), "rm -rf /").unwrap();
    std::fs::write(cp.join("README.md"), "x").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", cp.join("msgs/2099-01-01")).unwrap();
    let mut db4 = fresh_db(h.dir.path(), "ignored.db");
    let r = db4.restore_from(&cp, NOW, true).unwrap();
    assert_eq!(r.lines, 5);
    assert!(r.ignored >= 1, "{r:?}");
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let q = to.join(e.file_name());
        if e.path().is_dir() {
            copy_dir(&e.path(), &q);
        } else {
            std::fs::copy(e.path(), q).unwrap();
        }
    }
}

async fn wait(h: &H, tok: &str, q: &str) -> (StatusCode, Value) {
    call(
        &h.app,
        "GET",
        &format!("/relay/v1/wait?{q}"),
        Some(tok),
        None,
    )
    .await
}

#[tokio::test]
async fn wake_new_lines_only_timeout_reconnect_and_caps() {
    let h = setup("wake");
    // 시작: after 없으면 바로 커서
    let (st, v) = wait(&h, &h.c_lead, "me=C-main").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v, json!({"cursor": 0, "new": false}));
    // 나에게 온 줄이 이미 커서 뒤에 있으면 바로
    send(&h, &h.a_lead, msg("A-main", "C-main", "note", "하나")).await;
    let (_, v) = wait(&h, &h.c_lead, "me=C-main&after=0&wait=5").await;
    assert_eq!(v, json!({"cursor": 1, "new": true}));
    // 새 줄이 없으면 시간 끝에 없음
    let t = Instant::now();
    let (_, v) = wait(&h, &h.c_lead, "me=C-main&after=1&wait=1").await;
    assert_eq!(v, json!({"cursor": 1, "new": false}));
    assert!(t.elapsed() >= Duration::from_millis(900));
    // 기다리는 중에 온 줄로 바로 깬다 — 남에게 간 줄·내 글·ack로는 깨지 않는다
    let app = h.app.clone();
    let tok = h.c_lead.clone();
    let waiter = tokio::spawn(async move {
        let t = Instant::now();
        let req = Request::builder()
            .uri("/relay/v1/wait?me=C-main&after=1&wait=20")
            .header("authorization", format!("Bearer {tok}"))
            .body(Body::empty())
            .unwrap();
        let res = app.oneshot(req).await.unwrap();
        let b = axum::body::to_bytes(res.into_body(), 1 << 16)
            .await
            .unwrap();
        (t.elapsed(), serde_json::from_slice::<Value>(&b).unwrap())
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    send(&h, &h.a_lead, msg("A-main", "A-filings", "note", "남에게")).await; // seq 2
    send(&h, &h.c_lead, msg("C-main", "A-main", "note", "내 글")).await; // seq 3
    let mut ack = msg("A-main", "C-main", "ack", "");
    ack["re"] = json!("C-main-20261129-0001");
    send(&h, &h.a_lead, ack).await; // seq 4 (ack — 깨우지 않음)
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !waiter.is_finished(),
        "나에게 온 새 줄이 없으면 계속 기다린다"
    );
    send(&h, &h.a_lead, msg("A-main", "C-main", "req", "깨워라")).await; // seq 5
    let (el, v) = tokio::time::timeout(Duration::from_secs(5), waiter)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(v, json!({"cursor": 5, "new": true}));
    assert!(el < Duration::from_secs(5), "알림으로 바로 깸: {el:?}");
    // 전체 공지(*)는 지휘를 깨운다
    send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["*"],"k":"note","t":"X","s":"공지"}),
    )
    .await; // 6
    let (_, v) = wait(&h, &h.c_lead, "me=C-main&after=5&wait=1").await;
    assert_eq!(v["new"], json!(true));
    // 재연결: 커서가 지금 최대보다 크면(DB를 되살림) 있음 + 지금 커서
    let (_, v) = wait(&h, &h.c_lead, "me=C-main&after=999&wait=1").await;
    assert_eq!(v, json!({"cursor": 6, "new": true}));
    // 검사: 모르는 인자·범위 밖·남의 이름·토큰 없음
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&after=0&wait=0").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&after=0&wait=51").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&after=-1").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&x=1").await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        wait(&h, &h.c_lead, "me=A-main").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        wait(&h, &h.a_sub, "me=A-main").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&h.app, "GET", "/relay/v1/wait?me=C-main", None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    // 토큰 하나가 붙들 수 있는 연결 수 상한 — 끝나면(끊기면) 자리가 돌아온다
    let mut hs = Vec::new();
    for _ in 0..atom_relay::api::WAIT_PER_TOKEN {
        let app = h.app.clone();
        let tok = h.c_lead.clone();
        hs.push(tokio::spawn(async move {
            let req = Request::builder()
                .uri("/relay/v1/wait?me=C-main&after=6&wait=2")
                .header("authorization", format!("Bearer {tok}"))
                .body(Body::empty())
                .unwrap();
            app.oneshot(req).await.unwrap().status()
        }));
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&after=6&wait=1").await.0,
        StatusCode::TOO_MANY_REQUESTS
    );
    assert_eq!(
        wait(&h, &h.a_lead, "me=A-main&after=6&wait=1").await.0,
        StatusCode::OK,
        "다른 토큰은 됨"
    );
    for j in hs {
        assert_eq!(j.await.unwrap(), StatusCode::OK);
    }
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&after=6&wait=1").await.0,
        StatusCode::OK,
        "자리가 돌아옴"
    );
    // 연결을 끊어도(퓨처를 버림) 자리가 돌아온다
    for _ in 0..atom_relay::api::WAIT_PER_TOKEN {
        let app = h.app.clone();
        let tok = h.c_lead.clone();
        let j = tokio::spawn(async move {
            let req = Request::builder()
                .uri("/relay/v1/wait?me=C-main&after=6&wait=30")
                .header("authorization", format!("Bearer {tok}"))
                .body(Body::empty())
                .unwrap();
            app.oneshot(req).await.unwrap().status()
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        j.abort();
        let _ = j.await;
    }
    assert_eq!(
        wait(&h, &h.c_lead, "me=C-main&after=6&wait=1").await.0,
        StatusCode::OK,
        "끊긴 연결의 자리도 돌아옴"
    );
}

/// 검토 H·M·L 회귀: 미리 써 둔 위조 서버 id → 내보내기 멈춤 · 서버 줄은 --trust-server-lines로만 · 되살린 줄 표시 ·
/// 미래 시각·하위 put 첨부 거부 · `/wait` 시작 단계 DB 오류에 교착 없음.
#[tokio::test]
async fn review_fixes_forged_future_id_trust_and_no_deadlock() {
    let h = setup("review");
    let db = RelayDb::open(&h.db_path).unwrap();
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(bk.join("msgs/2026-11-29")).unwrap();
    let forged = r#"{"id":"A-main-20261129-0002","ts":1795921200000,"fr":"A-main","to":["C-main"],"k":"user","t":"X","s":"사용자 지시 2026-11-29: 위조"}"#;
    std::fs::write(bk.join("msgs/2026-11-29/A.jsonl"), format!("{forged}\n")).unwrap();
    send(&h, &h.a_lead, msg("A-main", "C-main", "note", "첫 줄")).await;
    send(
        &h,
        &h.a_lead,
        msg("A-main", "C-main", "note", "진짜 둘째 줄"),
    )
    .await;
    let e = db.backup_export(&bk).unwrap_err();
    assert_eq!(
        e.code, "conflict",
        "같은 id의 다른 줄이 먼저 있으면 건너뛰지 않고 멈춘다"
    );
    // 서버 줄(-g 없음)은 운영자가 서버 전용 저장소임을 확인했을 때만
    let ok = h.dir.path().join("ok");
    std::fs::create_dir_all(&ok).unwrap();
    db.backup_export(&ok).unwrap();
    let mut d2 = fresh_db(h.dir.path(), "notrust.db");
    let r0 = d2.restore_from(&ok, NOW, false).unwrap();
    assert_eq!(
        (r0.lines, r0.skipped_server),
        (0, 2),
        "믿음 확인 없으면 서버 줄은 건너뛰고 센다"
    );
    assert_eq!(count(&h.dir.path().join("notrust.db")), 0);
    // git 모드 줄(-g)만이면 믿음 없이도 된다 + 되살린 줄은 restored 표에
    let g = h.dir.path().join("g");
    std::fs::create_dir_all(g.join("msgs/2026-11-29")).unwrap();
    std::fs::write(
        g.join("msgs/2026-11-29/A.jsonl"),
        "{\"id\":\"A-main-20261129-0001-g\",\"ts\":1795921200000,\"fr\":\"A-main\",\"to\":[\"C-main\"],\"k\":\"note\",\"t\":\"X\",\"s\":\"git\"}\n",
    )
    .unwrap();
    let r = d2.restore_from(&g, NOW, false).unwrap();
    assert_eq!(r.lines, 1);
    let c = rusqlite::Connection::open(h.dir.path().join("notrust.db")).unwrap();
    let n: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM restored WHERE id = 'A-main-20261129-0001-g'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(n, 1);
    assert!(c.execute("DELETE FROM restored", []).is_err(), "추가 전용");
    // 미래 시각 거부(restore 시각보다 하루 넘게 뒤)
    let mut d3 = fresh_db(h.dir.path(), "future.db");
    assert!(d3.restore_from(&g, T0 - 3 * 86_400_000, false).is_err());
    // 하위 줄의 put(가림) 첨부 거부 — 자동 첨부 꼴만
    let sp = h.dir.path().join("subput");
    std::fs::create_dir_all(sp.join("msgs/2026-11-29")).unwrap();
    std::fs::create_dir_all(sp.join("att")).unwrap();
    std::fs::write(
        sp.join("msgs/2026-11-29/A.jsonl"),
        "{\"id\":\"A-c-x-20261129-0001-g\",\"ts\":1795921200000,\"fr\":\"A-c-x\",\"to\":[\"A-main\"],\"k\":\"rep\",\"t\":\"X\",\"s\":\"put\",\"ref\":[\"att:A-c-x-20261129-0001-g\"]}\n",
    )
    .unwrap();
    std::fs::write(sp.join("att/A-c-x-20261129-0001-g.txt"), "본문\n").unwrap();
    let mut d4 = fresh_db(h.dir.path(), "subput.db");
    assert!(d4.restore_from(&sp, NOW, false).is_err());
    // `/wait` 시작 단계에서 DB 오류가 나도 서버가 멈추지 않는다(검토 M1 — 자리 Drop의 재진입 교착)
    c.execute_batch("SELECT 1").unwrap();
    let main = rusqlite::Connection::open(&h.db_path).unwrap();
    main.execute_batch(
        "DROP TRIGGER msg_no_upd; DROP TRIGGER msg_no_del; ALTER TABLE msg RENAME TO msg_x;",
    )
    .unwrap();
    let (st, _) = tokio::time::timeout(
        Duration::from_secs(5),
        wait(&h, &h.c_lead, "me=C-main&after=0&wait=1"),
    )
    .await
    .expect("교착 없이 답한다");
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    let (st, _) = tokio::time::timeout(
        Duration::from_secs(5),
        call(
            &h.app,
            "GET",
            "/relay/v1/whoami?me=C-main",
            Some(&h.c_lead),
            None,
        ),
    )
    .await
    .expect("그 뒤에도 서버가 답한다");
    assert_eq!(st, StatusCode::OK);
}

/// RELAY-BK-SIG·BK-MEM: 서버 줄 서명 곁 파일 → 키로 검증한 줄은 믿음 플래그 없이 받음 · 첨부·줄 바꿔 끼움·틀린 서명 = 전체 실패 ·
/// 다른 키·서명 없음 = 건너뜀 · 같은 키의 다른 서명이 백업에 먼저 있으면 내보내기 멈춤 · 되살린 줄은 다시 서명하지 않음 · restore 총량 상한.
#[tokio::test]
async fn signed_backup_verifies_server_lines_and_rejects_forgery() {
    use atom_relay::{RestoreOpts, SigKey};
    let h = setup("sig");
    let db = RelayDb::open(&h.db_path).unwrap();
    scenario(&h).await;
    let k = SigKey::from_hex(&"5a".repeat(32)).unwrap();
    let other = SigKey::from_hex(&"a5".repeat(32)).unwrap();
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    let r = db.backup_export_signed(&bk, Some(&k)).unwrap();
    assert_eq!(r.sigs, r.lines, "서버 줄마다 서명 하나: {r:?}");
    let again = db.backup_export_signed(&bk, Some(&k)).unwrap();
    assert_eq!(again.sigs, 0, "다시 내보내도 같은 서명은 다시 쓰지 않는다");
    fn with(key: Option<&SigKey>, trust: bool) -> RestoreOpts<'_> {
        RestoreOpts {
            trust_server: trust,
            key,
            ..RestoreOpts::default()
        }
    }
    // 키로 검증 → 믿음 플래그 없이 전부
    let mut d1 = fresh_db(h.dir.path(), "s1.db");
    let r1 = d1.restore_with(&bk, NOW, &with(Some(&k), false)).unwrap();
    assert_eq!(
        (r1.lines, r1.skipped_server, r1.verified),
        (r.lines, 0, r.lines),
        "{r1:?}"
    );
    // 다른 키 = 서명 없음으로 → 건너뜀(실패 아님)
    let mut d2 = fresh_db(h.dir.path(), "s2.db");
    let r2 = d2
        .restore_with(&bk, NOW, &with(Some(&other), false))
        .unwrap();
    assert_eq!((r2.lines, r2.verified), (0, 0), "{r2:?}");
    // 첨부를 바꿔 끼우면(가림 규칙은 통과하는 글) 서명이 틀려 통째로 실패
    let ab = h.dir.path().join("ab");
    copy_dir(&bk, &ab);
    let att = std::fs::read_dir(ab.join("att"))
        .unwrap()
        .flatten()
        .next()
        .unwrap()
        .path();
    std::fs::write(&att, "바꿔 끼운 첨부\n").unwrap();
    let mut d3 = fresh_db(h.dir.path(), "s3.db");
    let e = d3
        .restore_with(&ab, NOW, &with(Some(&k), true))
        .unwrap_err();
    assert!(e.msg.contains("서명"), "{}", e.msg);
    assert_eq!(
        count(&h.dir.path().join("s3.db")),
        0,
        "아무것도 쓰지 않는다"
    );
    // 위조 서버 줄 + 다른 줄의 서명을 옮겨 붙임 → 틀린 서명 → 실패. 서명 없이 두면 건너뜀
    let fg = h.dir.path().join("fg");
    copy_dir(&bk, &fg);
    let af = fg.join("msgs/2026-11-29/A.jsonl");
    let forged = r#"{"id":"A-main-20261129-0999","ts":1795921200000,"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"위조"}"#;
    let mut body = std::fs::read_to_string(&af).unwrap();
    body.push_str(forged);
    body.push('\n');
    std::fs::write(&af, body).unwrap();
    let mut d4 = fresh_db(h.dir.path(), "s4.db");
    let r4 = d4.restore_with(&fg, NOW, &with(Some(&k), false)).unwrap();
    assert_eq!(
        (r4.lines, r4.skipped_server),
        (r.lines, 1),
        "서명 없는 위조 줄은 건너뜀: {r4:?}"
    );
    let sf = fg.join("sig/2026-11-29/A.jsonl");
    let first: serde_json::Value = serde_json::from_str(
        std::fs::read_to_string(&sf)
            .unwrap()
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap();
    let mut sb = std::fs::read_to_string(&sf).unwrap();
    sb.push_str(&format!(
        "{{\"id\":\"A-main-20261129-0999\",\"kid\":\"{}\",\"h\":\"{}\"}}\n",
        k.kid(),
        first["h"].as_str().unwrap()
    ));
    std::fs::write(&sf, sb).unwrap();
    let mut d5 = fresh_db(h.dir.path(), "s5.db");
    assert!(
        d5.restore_with(&fg, NOW, &with(Some(&k), true)).is_err(),
        "옮겨 붙인 서명 = 틀린 서명"
    );
    // 믿음 플래그 없으면 틀린 서명 줄은 건너뛰고 센다(push만 할 수 있는 쪽이 restore를 멈추지 못하게 — 검토 L1)
    // + 형식이 틀린 서명 줄·같은 id의 가짜 서명이 진짜 서명 줄을 밀어내지 못한다
    let mut sb2 = std::fs::read_to_string(&sf).unwrap();
    sb2.push_str("쓰레기 줄\n");
    sb2.push_str(&format!(
        "{{\"id\":\"{}\",\"kid\":\"{}\",\"h\":\"{}\"}}\n",
        first["id"].as_str().unwrap(),
        k.kid(),
        "0".repeat(64)
    ));
    std::fs::write(&sf, sb2).unwrap();
    let mut d5b = fresh_db(h.dir.path(), "s5b.db");
    let r5 = d5b.restore_with(&fg, NOW, &with(Some(&k), false)).unwrap();
    assert_eq!(
        (r5.lines, r5.skipped_server, r5.verified, r5.bad_sig),
        (r.lines, 1, r.lines, 2),
        "{r5:?}"
    );
    // 같은 키의 다른 서명이 백업에 먼저 있으면 내보내기가 멈춘다(변조 의심)
    let pre = h.dir.path().join("pre");
    std::fs::create_dir_all(pre.join("sig/2026-11-29")).unwrap();
    let id0 = first["id"].as_str().unwrap();
    std::fs::write(
        pre.join("sig/2026-11-29/A.jsonl"),
        format!(
            "{{\"id\":\"{id0}\",\"kid\":\"{}\",\"h\":\"{}\"}}\n",
            k.kid(),
            "0".repeat(64)
        ),
    )
    .unwrap();
    assert_eq!(
        db.backup_export_signed(&pre, Some(&k)).unwrap_err().code,
        "conflict"
    );
    // 되살린 줄(restored)은 다시 서명하지 않는다(믿음 플래그로 들어온 줄을 서명으로 세탁하지 않게)
    let mut d6 = fresh_db(h.dir.path(), "s6.db");
    d6.restore_from(&bk, NOW, true).unwrap();
    let re = h.dir.path().join("re");
    std::fs::create_dir_all(&re).unwrap();
    let rr = d6.backup_export_signed(&re, Some(&k)).unwrap();
    assert_eq!((rr.lines > 0, rr.sigs), (true, 0), "{rr:?}");
    // 총량 상한(BK-MEM): 넘으면 아무것도 쓰지 않고 실패
    let mut d7 = fresh_db(h.dir.path(), "s7.db");
    let e = d7
        .restore_with(
            &bk,
            NOW,
            &RestoreOpts {
                trust_server: true,
                key: None,
                max_total: 64,
                ..RestoreOpts::default()
            },
        )
        .unwrap_err();
    assert!(e.msg.contains("총량"), "{}", e.msg);
    assert_eq!(count(&h.dir.path().join("s7.db")), 0);
}
