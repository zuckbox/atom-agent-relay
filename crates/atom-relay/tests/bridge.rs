//! RELAY-BRIDGE 시험 — 서버 ↔ git 모드 다리: 왕복(A site → C git → A site)·중복 0·순서·재시작 멱등·명부 밖 이름·서명 틀린 줄 거부.
//! 임시 폴더(TempDir)만 쓴다 — 실제 서버·원격 저장소 없음.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::{router, AppState, Limits, RelayDb, Role};
use relay_testutil::TempDir;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

const T0: i64 = 1_795_921_200_000; // 2026-11-29 12:00 KST
const NOW: i64 = T0 + 2 * 86_400_000; // restore 시각

#[allow(dead_code)]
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
    let dir = TempDir::new(format!("relay-bridge-{name}-{}", std::process::id()));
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

const DAY: &str = "2026-11-29";

fn gline(id: &str, fr: &str, to: &str, k: &str, re: Option<&str>, s: &str) -> String {
    let re = re.map(|r| format!(",\"re\":\"{r}\"")).unwrap_or_default();
    format!(
        "{{\"id\":\"{id}\",\"ts\":{},\"fr\":\"{fr}\",\"to\":[\"{to}\"],\"k\":\"{k}\",\"t\":\"RELAY-BRIDGE\"{re},\"s\":\"{s}\"}}",
        T0 + 5000
    )
}

fn append(path: &Path, line: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut s = std::fs::read_to_string(path).unwrap_or_default();
    s.push_str(line);
    s.push('\n');
    std::fs::write(path, s).unwrap();
}

fn fresh(dir: &Path, name: &str) -> RelayDb {
    let db = RelayDb::open(&dir.join(name)).unwrap();
    roster(&db);
    db
}

#[tokio::test]
async fn roundtrip_a_site_c_git_a_site_no_dup_order_restart_idempotent() {
    let h = setup("rt");
    let live = h.dir.path().join("live"); // relay-live 작업 사본
    std::fs::create_dir_all(&live).unwrap();
    let id1 = send(&h, &h.a_lead, msg("A-main", "C-main", "req", "첫째")).await;
    let idx = send(
        &h,
        &h.a_lead,
        msg("A-main", "A-filings", "note", "서버끼리"),
    )
    .await;
    let id2 = send(&h, &h.a_lead, msg("A-main", "C-main", "note", "둘째")).await;
    let mut put = msg("A-main", "C-main", "req", "셋째 첨부");
    put["att"] = json!("근거 1\n근거 2\n");
    put["att_note"] = json!(true);
    let id3 = send(&h, &h.a_lead, put).await;

    let db = RelayDb::open(&h.db_path).unwrap();
    // ① 서버 → git: 서버 줄 전부, 서버 id·줄 그대로, seq 순서, 첨부 포함
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.atts, r.skipped), (4, 1, 0), "{r:?}");
    let f = live.join(format!("msgs/{DAY}/A.jsonl"));
    let body = std::fs::read_to_string(&f).unwrap();
    let ids: Vec<String> = body
        .lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        ids,
        vec![id1.clone(), idx.clone(), id2.clone(), id3.clone()],
        "전체 복사·seq 순서 유지"
    );
    assert!(ids.iter().all(|i| !i.ends_with("-g")));
    assert!(live.join(format!("att/{id3}.txt")).exists());
    // 같은 줄이 서버 백업 내보내기와 바이트까지 같다(서버가 쓴 그대로)
    let bk0 = h.dir.path().join("bk0");
    std::fs::create_dir_all(&bk0).unwrap();
    db.backup_export(&bk0).unwrap();
    let all = std::fs::read_to_string(bk0.join(format!("msgs/{DAY}/A.jsonl"))).unwrap();
    for l in body.lines() {
        assert!(all.lines().any(|x| x == l), "서버 줄 그대로");
    }
    // ② 다시·재시작(새 DB 연결, 커서 없이) 해도 한 번만
    let db2 = RelayDb::open(&h.db_path).unwrap();
    let r2 = db2.bridge_export(&live, 0).unwrap();
    assert_eq!((r2.lines, r2.atts, r2.skipped), (0, 0, 4));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), body);
    let r2b = db2.bridge_export(&live, r.upto).unwrap();
    assert_eq!((r2b.lines, r2b.skipped), (0, 0));

    // ③ C(git 모드)가 답·새 글 — id는 -g
    let cf = live.join(format!("msgs/{DAY}/C.jsonl"));
    append(
        &cf,
        &gline(
            "C-main-20261129-0001-g",
            "C-main",
            "A-main",
            "ack",
            Some(&id1),
            "확인",
        ),
    );
    append(
        &cf,
        &gline(
            "C-main-20261129-0002-g",
            "C-main",
            "A-main",
            "note",
            None,
            "새 글",
        ),
    );
    // git 모드끼리의 줄(D → C)은 서버에 들어오지만 다시 git으로 나가지 않는다
    append(
        &live.join(format!("msgs/{DAY}/D.jsonl")),
        &gline(
            "D-main-20261129-0001-g",
            "D-main",
            "C-main",
            "note",
            None,
            "D에서",
        ),
    );
    let mut d = RelayDb::open(&h.db_path).unwrap();
    d.roster_add("D-main", Role::Lead, T0).unwrap();
    // ④ git → 서버: 서버 줄(다리가 붙인 것)은 같은 줄로 알아보고 `same`, 답은 버려지지 않는다
    let rr = d.restore_from(&live, NOW, false).unwrap();
    assert_eq!(
        (rr.lines, rr.same, rr.skipped_server, rr.bad_sig),
        (3, 4, 0, 0),
        "{rr:?}"
    );
    // 서버 모드 A가 C의 답을 본다
    let th = d.thread("RELAY-BRIDGE").unwrap().join("\n");
    assert!(th.contains("C-main-20261129-0001-g"), "{th}");
    // ⑤ 고리 없음: -g 줄은 다시 나가지 않고, 다시 돌려도 변화 0
    let r3 = d.bridge_export(&live, 0).unwrap();
    assert_eq!((r3.lines, r3.atts), (0, 0), "-g 줄(D→C 포함)은 보내지 않음");
    let before = snapshot(&live);
    let rr2 = d.restore_from(&live, NOW, false).unwrap();
    assert_eq!((rr2.lines, rr2.same), (0, 7), "{rr2:?}");
    d.bridge_export(&live, 0).unwrap();
    assert_eq!(snapshot(&live), before, "파일 불변");
    // ⑥ 사본을 지우고 relay-live 내용만 복사한 새 사본에서도 같은 결과(재시작)
    let live2 = h.dir.path().join("live2");
    copy_dir(&live, &live2);
    let r4 = d.bridge_export(&live2, 0).unwrap();
    assert_eq!((r4.lines, r4.skipped), (0, 4));
    assert_eq!(snapshot(&live2), before);
}

fn copy_dir(a: &Path, b: &Path) {
    std::fs::create_dir_all(b).unwrap();
    for e in std::fs::read_dir(a).unwrap().flatten() {
        let (p, q) = (e.path(), b.join(e.file_name()));
        if p.is_dir() {
            copy_dir(&p, &q);
        } else {
            std::fs::copy(&p, &q).unwrap();
        }
    }
}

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

#[tokio::test]
async fn rejects_unknown_names_forged_ids_and_bad_signatures() {
    let h = setup("rej");
    let live = h.dir.path().join("live");
    std::fs::create_dir_all(&live).unwrap();
    let id1 = send(&h, &h.a_lead, msg("A-main", "C-main", "req", "원본")).await;
    let db = RelayDb::open(&h.db_path).unwrap();
    db.bridge_export(&live, 0).unwrap();
    let orig = std::fs::read_to_string(live.join(format!("msgs/{DAY}/A.jsonl"))).unwrap();
    let mut d = RelayDb::open(&h.db_path).unwrap();

    // 명부에 없는 이름의 -g 줄 → 전체 거부(DB 불변)
    let zf = live.join(format!("msgs/{DAY}/Z.jsonl"));
    append(
        &zf,
        &gline(
            "Z-main-20261129-0001-g",
            "Z-main",
            "A-main",
            "note",
            None,
            "x",
        ),
    );
    assert!(d.restore_from(&live, NOW, false).is_err());
    std::fs::remove_file(&zf).unwrap();
    let cf = live.join(format!("msgs/{DAY}/C.jsonl"));
    append(
        &cf,
        &gline(
            "C-ghost-20261129-0001-g",
            "C-ghost",
            "A-main",
            "note",
            None,
            "x",
        ),
    );
    assert!(
        d.restore_from(&live, NOW, false).is_err(),
        "명부에 없는 C-ghost"
    );
    std::fs::remove_file(&cf).unwrap();
    // 서버가 쓰지 않은 위조 서버 id(내용이 다름): 건너뛰고 센다 — DB의 줄은 그대로
    let forged = orig.replace("원본", "위조");
    std::fs::write(live.join(format!("msgs/{DAY}/A.jsonl")), &forged).unwrap();
    let r = d.restore_from(&live, NOW, false).unwrap();
    assert_eq!((r.lines, r.same, r.skipped_server), (0, 0, 1), "{r:?}");
    let th = d.thread("RELAY-AB3a").unwrap().join("\n");
    assert!(
        th.contains(&id1) && th.contains("원본") && !th.contains("위조"),
        "{th}"
    );
    // 다리는 같은 id의 다른 줄이 있으면 멈춘다(덮어쓰지 않음)
    let rc = db.bridge_export(&live, 0).unwrap();
    assert_eq!(rc.conflicts, 1, "위조 id는 건너뛰고 센다(멈추지 않음)");
    assert_eq!(
        std::fs::read_to_string(live.join(format!("msgs/{DAY}/A.jsonl"))).unwrap(),
        forged
    );

    // 서명: 서명된 백업에서 서버 줄을 고치면 서명이 틀려 받지 않는다
    use atom_relay::{RestoreOpts, SigKey};
    let k = SigKey::from_hex(&"5a".repeat(32)).unwrap();
    let bk = h.dir.path().join("bk");
    std::fs::create_dir_all(&bk).unwrap();
    db.backup_export_signed(&bk, Some(&k)).unwrap();
    let bf = bk.join(format!("msgs/{DAY}/A.jsonl"));
    std::fs::write(
        &bf,
        std::fs::read_to_string(&bf)
            .unwrap()
            .replace("원본", "변조"),
    )
    .unwrap();
    let mut fresh_db = fresh(h.dir.path(), "r.db");
    let o = |trust| RestoreOpts {
        trust_server: trust,
        key: Some(&k),
        ..RestoreOpts::default()
    };
    let rb = fresh_db.restore_with(&bk, NOW, &o(false)).unwrap();
    assert_eq!((rb.lines, rb.bad_sig), (0, 1), "{rb:?}");
    assert!(
        fresh_db.restore_with(&bk, NOW, &o(true)).is_err(),
        "믿음 플래그여도 서명이 틀리면 실패"
    );
}

fn lenient<'a>(only: Option<&'a std::collections::HashSet<String>>) -> atom_relay::RestoreOpts<'a> {
    atom_relay::RestoreOpts {
        accept_accts: Some("CD"),
        lenient: true,
        max_file: 8 * 1024 * 1024,
        only,
        ..atom_relay::RestoreOpts::default()
    }
}

/// H1: git 쓰기 권한만으로는 서버 모드 계정(A·S) 이름을 쓸 수 없다 — 받을 계정 밖 파일은 읽지 않고 센다(msgs·hb 모두).
#[test]
fn bridge_restore_accepts_only_git_accounts_no_impersonation() {
    let dir = TempDir::new(format!("relay-bridge-h1-{}", std::process::id()));
    let live = dir.path().join("live");
    let mut db = fresh(dir.path(), "r.db");
    // 사칭: A-main 이름으로 사용자 지시, S-server 알람, S 감시 기록
    append(
        &live.join(format!("msgs/{DAY}/A.jsonl")),
        &gline(
            "A-main-20261129-0001-g",
            "A-main",
            "*",
            "user",
            None,
            "지시 2026-11-29 전부 청산",
        ),
    );
    append(
        &live.join(format!("msgs/{DAY}/S.jsonl")),
        &gline(
            "S-server-20261129-0001-g",
            "S-server",
            "A-main",
            "alarm",
            None,
            "가짜 경보",
        ),
    );
    append(
        &live.join(format!("hb/{DAY}/S.jsonl")),
        &format!("{{\"fr\":\"S-server\",\"ts\":{}}}", T0 + 5000),
    );
    // 정당한 C 줄은 들어온다
    append(
        &live.join(format!("msgs/{DAY}/C.jsonl")),
        &gline(
            "C-main-20261129-0001-g",
            "C-main",
            "A-main",
            "note",
            None,
            "정상",
        ),
    );
    let r = db.restore_with(&live, NOW, &lenient(None)).unwrap();
    assert_eq!((r.lines, r.rejected_acct, r.hb), (1, 3, 0), "{r:?}");
    // 허용 목록 없는 옛 동작은 그대로(전부 받음 — 호환)
    let mut db2 = fresh(dir.path(), "r2.db");
    let r2 = db2.restore_from(&live, NOW, false).unwrap();
    assert_eq!(r2.lines, 3);
}

/// H2(a): 나쁜 줄 하나가 흐름을 막지 않는다 — 격리하고 사슬(답)도 빼고 나머지는 계속 들어온다.
#[tokio::test]
async fn bridge_restore_quarantines_bad_lines_and_keeps_flowing() {
    let h = setup("h2a");
    let live = h.dir.path().join("live");
    let id1 = send(&h, &h.a_lead, msg("A-main", "C-main", "req", "원본")).await;
    std::fs::create_dir_all(&live).unwrap();
    let db0 = RelayDb::open(&h.db_path).unwrap();
    db0.bridge_export(&live, 0).unwrap();
    let cf = live.join(format!("msgs/{DAY}/C.jsonl"));
    // 정상 답 · 모르는 열쇠 · 없는 줄에 답 · 명부에 없는 이름(C-ghost) · 그 줄에 답한 사슬 · 자기 글에 답 · 정상 새 글
    append(
        &cf,
        &gline(
            "C-main-20261129-0001-g",
            "C-main",
            "A-main",
            "ack",
            Some(&id1),
            "확인",
        ),
    );
    append(
        &cf,
        r#"{"id":"C-main-20261129-0002-g","ts":1795921205000,"fr":"C-main","to":["A-main"],"k":"note","t":"X","s":"x","zzz":1}"#,
    );
    append(
        &cf,
        &gline(
            "C-main-20261129-0003-g",
            "C-main",
            "A-main",
            "ack",
            Some("A-main-20261129-9999"),
            "없는 줄",
        ),
    );
    append(
        &cf,
        &gline(
            "C-ghost-20261129-0001-g",
            "C-ghost",
            "A-main",
            "note",
            None,
            "모르는 이름",
        ),
    );
    append(
        &cf,
        &gline(
            "C-main-20261129-0004-g",
            "C-main",
            "A-main",
            "ack",
            Some("C-main-20261129-0003-g"),
            "사슬",
        ),
    );
    append(
        &cf,
        &gline(
            "C-main-20261129-0005-g",
            "C-main",
            "A-main",
            "ack",
            Some("C-main-20261129-0001-g"),
            "자기 글에 답",
        ),
    );
    append(
        &cf,
        &gline(
            "C-main-20261129-0006-g",
            "C-main",
            "A-main",
            "note",
            None,
            "정상 새 글",
        ),
    );
    // 서버 id 모양(-g 없음)인데 DB에 없는 줄 = 위조 서버 줄 — 건너뛰고 센다
    append(
        &cf,
        &gline(
            "C-main-20261129-0007",
            "C-main",
            "A-main",
            "note",
            None,
            "위조 서버 줄",
        ),
    );
    let mut d = RelayDb::open(&h.db_path).unwrap();
    let r = d.restore_with(&live, NOW, &lenient(None)).unwrap();
    // 들어온 것: 0001·0006 (+ 서버 줄은 same). 격리: 0002·0003·ghost·0004(사슬)·0005(자기 글)
    assert_eq!((r.lines, r.same, r.skipped_server), (2, 0, 1), "{r:?}");
    assert_eq!(r.quarantined, 5, "{r:?}");
    assert_eq!(
        r.rejected_acct, 0,
        "다리가 붙인 서버 줄(DB와 같음)은 사칭이 아니다: {r:?}"
    );
    assert!(r
        .quarantine_log
        .iter()
        .all(|q| !q.contains("자기 글에 답") || q.contains("restore")));
    // 다시 돌려도 같은 결과(멱등)
    let r2 = d.restore_with(&live, NOW, &lenient(None)).unwrap();
    assert_eq!((r2.lines, r2.quarantined), (0, 5));
    // 옛(엄격) 모드는 그대로 실패한다
    let mut d2 = fresh(h.dir.path(), "strict.db");
    assert!(d2.restore_from(&live, NOW, true).is_err());
}

/// H2(b): git에 서버 id를 먼저 선점한 줄(내용이 다름)은 그 id만 건너뛰고 센다 — 나머지는 계속 내보낸다.
#[tokio::test]
async fn bridge_export_skips_preempted_ids_and_counts_conflicts() {
    let h = setup("h2b");
    let live = h.dir.path().join("live");
    let id1 = send(&h, &h.a_lead, msg("A-main", "C-main", "req", "첫째")).await;
    // 선점: 서버가 아직 안 쓴 다음 id를 위조해 git에 먼저 쓴다
    let next = id1.replace("0001", "0002");
    let f = live.join(format!("msgs/{DAY}/A.jsonl"));
    append(&f, &format!(
        "{{\"id\":\"{next}\",\"ts\":{},\"fr\":\"A-main\",\"to\":[\"C-main\"],\"k\":\"note\",\"t\":\"X\",\"s\":\"선점\"}}", T0 + 1));
    let _id2 = send(&h, &h.a_lead, msg("A-main", "C-main", "note", "둘째 진짜")).await;
    let id3 = send(&h, &h.a_lead, msg("A-main", "C-main", "note", "셋째")).await;
    let db = RelayDb::open(&h.db_path).unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.conflicts), (2, 1), "{r:?}");
    let body = std::fs::read_to_string(&f).unwrap();
    assert!(
        body.contains("선점") && !body.contains("둘째 진짜"),
        "선점 줄은 고치지 않음"
    );
    assert!(body.contains(&id3), "나머지는 계속 흐름");
    // 서버 모드 계정(A) 파일은 다리 restore가 읽지 않는다(사칭 차단) — 선점 줄이 DB로 들어오지 않는다
    let mut d = RelayDb::open(&h.db_path).unwrap();
    let rr = d.restore_with(&live, NOW, &lenient(None)).unwrap();
    assert_eq!((rr.lines, rr.rejected_acct), (0, 1), "{rr:?}");
}

/// M2: 기준점 뒤에 바뀐 파일만 읽는다(목록에 없는 파일은 읽지 않음) · 큰 파일은 거부 대신 격리.
#[test]
fn bridge_restore_only_listed_files_and_caps_size() {
    let dir = TempDir::new(format!("relay-bridge-m2-{}", std::process::id()));
    let live = dir.path().join("live");
    append(
        &live.join(format!("msgs/{DAY}/C.jsonl")),
        &gline(
            "C-main-20261129-0001-g",
            "C-main",
            "A-main",
            "note",
            None,
            "읽지 않음",
        ),
    );
    append(
        &live.join(format!("msgs/{DAY}/D.jsonl")),
        &gline(
            "D-main-20261129-0001-g",
            "D-main",
            "A-main",
            "note",
            None,
            "읽음",
        ),
    );
    let mut db = fresh(dir.path(), "r.db");
    db.roster_add("D-main", Role::Lead, T0).unwrap();
    let only: std::collections::HashSet<String> =
        [format!("msgs/{DAY}/D.jsonl")].into_iter().collect();
    let r = db.restore_with(&live, NOW, &lenient(Some(&only))).unwrap();
    assert_eq!(r.lines, 1, "{r:?}");
    // 큰 파일(상한 초과)은 격리·경보 대상으로 세고 다른 파일은 계속
    let big = live.join(format!("msgs/{DAY}/C.jsonl"));
    let o = atom_relay::RestoreOpts {
        max_file: 100,
        ..lenient(None)
    };
    let r2 = db.restore_with(&live, NOW, &o).unwrap();
    assert!(r2.quarantined >= 1 && big.exists(), "{r2:?}");
}

/// M1: 경보는 S-server `alarm` 줄로 지휘 수신함에 닿고(코드·횟수만), 잘못된 코드는 거부한다.
#[test]
fn bridge_alarm_reaches_leads_with_code_and_count_only() {
    let dir = TempDir::new(format!("relay-bridge-m1-{}", std::process::id()));
    let mut db = fresh(dir.path(), "r.db");
    let id = db.bridge_alarm("bridge_quarantine", 3, T0).unwrap();
    assert!(id.starts_with("S-server-"), "{id}");
    let th = db.thread("RELAY-BRIDGE").unwrap().join("\n");
    assert!(
        th.contains("\"k\":\"alarm\"") && th.contains("bridge_quarantine 3건"),
        "{th}"
    );
    assert!(
        th.contains("A-main") && th.contains("C-main"),
        "지휘 모두에게"
    );
    assert!(db.bridge_alarm("Bad Code", 1, T0).is_err());
    assert!(db.bridge_alarm("", 1, T0).is_err());
}

/// M-new: relay-live의 파일 모양(9MB 초과·파일 링크·폴더 링크·비UTF-8) 하나로 export 전체가 멈추지 않는다 —
/// 문제 있는 (날짜, 계정) 파일의 서버 줄만 conflicts로 세고, 다른 파일의 줄은 계속 나간다.
#[tokio::test]
async fn bridge_export_survives_bad_file_shapes() {
    let h = setup("shapes");
    let _a = send(&h, &h.a_lead, msg("A-main", "C-main", "req", "A 줄")).await;
    let mut put = msg("S-server", "A-main", "out", "S 줄");
    put["att"] = json!("첨부 1\n첨부 2\n");
    let _s = send(&h, &h.s_srv, put).await;
    let db = RelayDb::open(&h.db_path).unwrap();
    let day = format!("msgs/{DAY}");

    // ① 9MB 초과 파일
    let live = h.dir.path().join("big");
    std::fs::create_dir_all(live.join(&day)).unwrap();
    std::fs::write(live.join(&day).join("A.jsonl"), vec![b'x'; 9 * 1024 * 1024]).unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!(
        (r.lines, r.conflicts),
        (1, 1),
        "큰 파일: A 줄만 건너뜀, S 줄은 나감 {r:?}"
    );
    assert!(live.join(&day).join("S.jsonl").exists());

    // ② 파일 링크
    let live = h.dir.path().join("flink");
    std::fs::create_dir_all(live.join(&day)).unwrap();
    std::fs::write(h.dir.path().join("elsewhere"), "x\n").unwrap();
    std::os::unix::fs::symlink(
        h.dir.path().join("elsewhere"),
        live.join(&day).join("A.jsonl"),
    )
    .unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.conflicts), (1, 1), "파일 링크 {r:?}");
    assert_eq!(
        std::fs::read_to_string(h.dir.path().join("elsewhere")).unwrap(),
        "x\n",
        "링크 대상은 안 건드림"
    );

    // ③ 비UTF-8
    let live = h.dir.path().join("utf");
    std::fs::create_dir_all(live.join(&day)).unwrap();
    std::fs::write(live.join(&day).join("A.jsonl"), [0xff, 0xfe, b'\n']).unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.conflicts), (1, 1), "비UTF-8 {r:?}");

    // ④ 첨부 폴더 링크: 첨부 줄(S)만 건너뛰고 A 줄은 나간다
    let live = h.dir.path().join("alink");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::create_dir_all(h.dir.path().join("attelse")).unwrap();
    std::os::unix::fs::symlink(h.dir.path().join("attelse"), live.join("att")).unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.conflicts), (1, 1), "att 폴더 링크 {r:?}");
    assert_eq!(
        std::fs::read_dir(h.dir.path().join("attelse"))
            .unwrap()
            .count(),
        0
    );

    // ⑤ 날짜 폴더 링크: 그 아래 파일 모두 건너뜀(전체는 멈추지 않고 Ok)
    let live = h.dir.path().join("dlink");
    std::fs::create_dir_all(live.join("msgs")).unwrap();
    std::fs::create_dir_all(h.dir.path().join("dayelse")).unwrap();
    std::os::unix::fs::symlink(h.dir.path().join("dayelse"), live.join(&day)).unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.conflicts), (0, 2), "날짜 폴더 링크 {r:?}");
    assert_eq!(
        std::fs::read_dir(h.dir.path().join("dayelse"))
            .unwrap()
            .count(),
        0
    );

    // 정상 사본은 그대로 나간다
    let live = h.dir.path().join("ok");
    std::fs::create_dir_all(&live).unwrap();
    let r = db.bridge_export(&live, 0).unwrap();
    assert_eq!((r.lines, r.atts, r.conflicts), (2, 1, 0), "{r:?}");

    // 다리가 복사한 서버 모드 계정 파일·첨부는 사칭으로 세지 않는다(오경보 방지)
    let mut d = RelayDb::open(&h.db_path).unwrap();
    let rr = d.restore_with(&live, NOW, &lenient(None)).unwrap();
    assert_eq!(rr.rejected_acct, 0, "{rr:?}");
}
