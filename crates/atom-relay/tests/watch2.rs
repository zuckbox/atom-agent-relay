//! RELAY-WATCH 2단계 시험 — 서버 inbox가 `out --re`를 답으로 닫음(받는 쪽인 요청에만), 감시 시각(`/wait` → `/hb`),
//! 작업 ID 경로(`/work/<ID>` — 주제·`w:<ID>`·답 사슬), restore의 `hb/`. 네트워크 바깥 호출 없음, 임시 폴더는 TempDir.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::{router, AppState, Limits, RelayDb, Role};
use relay_testutil::TempDir;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

const T0: i64 = 1_795_921_200_000; // 2026-11-29 12:00 KST

struct H {
    dir: TempDir,
    db_path: std::path::PathBuf,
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
        ("C-main", Role::Lead),
        ("S-server", Role::Server),
    ] {
        db.roster_add(n, r, T0).unwrap();
    }
}

fn setup(name: &str) -> H {
    let dir = TempDir::new(format!("relay-watch2-{name}-{}", std::process::id()));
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
    h: &H,
    method: &str,
    uri: &str,
    tok: &str,
    body: Option<Value>,
) -> (StatusCode, String) {
    let b = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {tok}"));
    let req = match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = h.app.clone().oneshot(req).await.unwrap();
    let st = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (st, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn send(h: &H, tok: &str, v: Value) -> (StatusCode, Value) {
    let (st, b) = call(h, "POST", "/relay/v1/msg", tok, Some(v)).await;
    (st, serde_json::from_str(&b).unwrap_or(Value::Null))
}

async fn ids(h: &H, uri: &str, tok: &str) -> Vec<String> {
    let (st, b) = call(h, "GET", uri, tok, None).await;
    assert_eq!(st, StatusCode::OK, "{uri}: {b}");
    b.lines()
        .map(|l| {
            serde_json::from_str::<Value>(l).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect()
}

#[tokio::test]
async fn server_out_re_closes_request_only_when_recipient() {
    let h = setup("outre");
    let (_, r1) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["S-server"],"k":"req","t":"RX-2h","s":"배포 점검"}),
    )
    .await;
    let req = r1["id"].as_str().unwrap().to_string();
    let (_, r2) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"req","t":"RX-2h","s":"남의 요청"}),
    )
    .await;
    let other = r2["id"].as_str().unwrap().to_string();
    assert_eq!(
        ids(&h, "/relay/v1/inbox?me=S-server", &h.s_srv).await,
        vec![req.clone()]
    );
    // 받는 쪽이 아닌 요청에 out --re는 거부(남의 요청을 닫지 않게 — 도구 put --re와 같은 판정)
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX-2h","re":other,"s":"결과"}),
    )
    .await;
    assert_eq!(
        (st, v["code"].as_str().unwrap_or("")),
        (StatusCode::FORBIDDEN, "not_recipient"),
        "{v}"
    );
    // re 없는 out은 그대로(아무것도 닫지 않음)
    let (st, _) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX-2h","s":"중간 결과"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        ids(&h, "/relay/v1/inbox?me=S-server", &h.s_srv).await,
        vec![req.clone()]
    );
    // out --re = 서버의 답 → 서버 inbox에서 닫힘, 요청한 쪽 inbox에는 그 결과가 보인다
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX-2h","re":req,"s":"결과: 통과"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(ids(&h, "/relay/v1/inbox?me=S-server", &h.s_srv)
        .await
        .is_empty());
    let out_id = v["id"].as_str().unwrap().to_string();
    assert!(ids(&h, "/relay/v1/inbox?me=A-main", &h.a_lead)
        .await
        .contains(&out_id));
    // 자기 글에 out --re도 거부(답 규칙과 같음)
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX-2h","re":out_id,"s":"x"}),
    )
    .await;
    assert_eq!(
        (st, v["code"].as_str().unwrap_or("")),
        (StatusCode::FORBIDDEN, "own_msg"),
        "{v}"
    );
}

#[tokio::test]
async fn wait_records_watch_time_and_hb_lists_it() {
    let h = setup("hb");
    let (st, b) = call(&h, "GET", "/relay/v1/hb", &h.c_lead, None).await;
    assert_eq!(
        (st, b.as_str()),
        (StatusCode::OK, ""),
        "감시 전에는 비어 있다"
    );
    let (st, _) = call(&h, "GET", "/relay/v1/wait?me=C-main", &h.c_lead, None).await;
    assert_eq!(st, StatusCode::OK);
    h.clock.store(T0 + 60_000, Ordering::SeqCst);
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/wait?me=A-main&after=0&wait=1",
        &h.a_lead,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    // 남의 이름으로 감시(교차 사칭)는 거부되고 기록되지 않는다
    h.clock.store(T0 + 120_000, Ordering::SeqCst);
    let (st, _) = call(&h, "GET", "/relay/v1/wait?me=C-main", &h.a_lead, None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // 하위 이름(명부 밖 — 꼴만 맞으면 끝없이 만들 수 있다)은 감시가 돌아도 기록하지 않는다(검토 M1)
    for i in 0..20 {
        let (st, _) = call(
            &h,
            "GET",
            &format!("/relay/v1/wait?me=A-c-a{i}"),
            &h.a_sub,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }
    // 잘못된 인자(wait 0)도 기록하지 않는다
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/wait?me=C-main&wait=0",
        &h.c_lead,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (_, b) = call(&h, "GET", "/relay/v1/hb", &h.s_srv, None).await;
    assert_eq!(
        b,
        format!(
            "{{\"fr\":\"A-main\",\"ts\":{}}}\n{{\"fr\":\"C-main\",\"ts\":{T0}}}\n",
            T0 + 60_000
        )
    );
    // 시각은 앞으로만(시계가 뒤로 가도 줄지 않음)
    h.clock.store(T0 - 1_000, Ordering::SeqCst);
    call(&h, "GET", "/relay/v1/wait?me=C-main", &h.c_lead, None).await;
    let db = RelayDb::open(&h.db_path).unwrap();
    assert_eq!(db.watch_seen().unwrap()[1], ("C-main".to_string(), T0));
    let n: i64 = rusqlite::Connection::open(&h.db_path)
        .unwrap()
        .query_row("SELECT COUNT(*) FROM watch_seen", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 2, "하위 이름은 표에 들어가지 않는다");
}

#[tokio::test]
async fn work_path_returns_id_lines_and_reply_chain() {
    let h = setup("work");
    let w = "RELAY-WATCH-2";
    let s = |v: Value| v["id"].as_str().unwrap().to_string();
    // 주제가 작업 ID
    let (_, a) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"req","t":w,"s":"하나"}),
    )
    .await;
    // 다른 주제 + w:<ID>
    let (_, b) = send(&h, &h.a_lead, json!({"fr":"A-main","to":["S-server"],"k":"req","t":"RX-2h","s":"둘","ref":[format!("w:{w}")]})).await;
    // 답과 답의 답(주제·ref 없음)
    let (_, c) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX-2h","re":s(b.clone()),"s":"결과"}),
    )
    .await;
    let (_, d) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["S-server"],"k":"ack","t":"RX-2h","re":s(c.clone()),"s":""}),
    )
    .await;
    // 요약 글자에만 있는 것·비슷한 ID(접두사)는 아니다
    send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"w:RELAY-WATCH-2 이야기"}),
    )
    .await;
    send(&h, &h.a_lead, json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"셋","ref":["w:RELAY-WATCH-20"]})).await;
    send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"RELAY-WATCH-20","s":"넷"}),
    )
    .await;
    let got = ids(&h, &format!("/relay/v1/work/{w}"), &h.c_lead).await;
    assert_eq!(got, vec![s(a), s(b), s(c), s(d)]);
    assert!(ids(&h, "/relay/v1/work/NOPE-1", &h.c_lead).await.is_empty());
    let (st, b) = call(&h, "GET", "/relay/v1/work/relay-watch", &h.c_lead, None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{b}");
    assert!(b.contains("bad_wid"));
    // 토큰별 분당 상한(줄 글자 훑기 — 검토 L1): 이번 분에 이미 3번 → 30번째까지 통과, 31번째 429, 다음 분에 풀림
    for _ in 3..30 {
        let (st, _) = call(&h, "GET", "/relay/v1/work/NOPE-1", &h.c_lead, None).await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, b) = call(&h, "GET", "/relay/v1/work/NOPE-1", &h.c_lead, None).await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{b}");
    let (st, _) = call(&h, "GET", "/relay/v1/work/NOPE-1", &h.a_lead, None).await;
    assert_eq!(st, StatusCode::OK, "다른 토큰은 따로 센다");
    h.clock.store(T0 + 60_000, Ordering::SeqCst);
    let (st, _) = call(&h, "GET", "/relay/v1/work/NOPE-1", &h.c_lead, None).await;
    assert_eq!(st, StatusCode::OK);
}

/// `S-*`(S 계정 지휘 전체 — 설계 3절)로 간 요청은 서버(지휘 아님)가 받는 쪽이 아니다: ack·out --re 모두 거부(1단계 전부터 ack가 그랬다 —
/// 서버에게 일을 줄 때는 이름 `S-server`로). 바꾸려면 설계(받는 쪽 의미)부터 — 검토 M2 둘째 줄, 검토자·C 결정 대기.
#[tokio::test]
async fn server_cannot_answer_account_broadcast_s_star() {
    let h = setup("sstar");
    let (st, r) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["S-*"],"k":"req","t":"RX-2h","s":"전체에"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    let id = r["id"].as_str().unwrap().to_string();
    for k in ["ack", "out"] {
        let (st, v) = send(
            &h,
            &h.s_srv,
            json!({"fr":"S-server","to":["A-main"],"k":k,"t":"RX-2h","re":id,"s":"x"}),
        )
        .await;
        assert_eq!(
            (st, v["code"].as_str().unwrap_or("")),
            (StatusCode::FORBIDDEN, "not_recipient"),
            "{k}: {v}"
        );
    }
}

/// 서버가 out+re를 답으로 강제하기 전에 쓴 줄(받는 쪽 아닌 요청·자기 out에 re)이 백업에 있어도 restore는 받는다(검토 M2 — 옛 판정).
#[tokio::test]
async fn restore_accepts_old_out_re_lines() {
    let h = setup("restore-old-out");
    let bk = h.dir.path().join("bk");
    let day = bk.join("msgs/2026-11-29");
    std::fs::create_dir_all(&day).unwrap();
    let a = format!(
        r#"{{"id":"A-main-20261129-0001-g","ts":{T0},"fr":"A-main","to":["C-main"],"k":"req","t":"X","s":"C에게"}}"#
    );
    let s1 = format!(
        r#"{{"id":"S-server-20261129-0001-g","ts":{},"fr":"S-server","to":["A-main"],"k":"out","t":"X","re":"A-main-20261129-0001-g","s":"남의 요청에 묶음"}}"#,
        T0 + 1000
    );
    let s2 = format!(
        r#"{{"id":"S-server-20261129-0002-g","ts":{},"fr":"S-server","to":["A-main"],"k":"out","t":"X","re":"S-server-20261129-0001-g","s":"자기 out에 묶음"}}"#,
        T0 + 2000
    );
    std::fs::write(day.join("A.jsonl"), a + "\n").unwrap();
    std::fs::write(day.join("S.jsonl"), s1 + "\n" + &s2 + "\n").unwrap();
    let mut db = RelayDb::open(&h.dir.path().join("r.db")).unwrap();
    roster(&db);
    let r = db.restore_from(&bk, T0 + 3_600_000, false).unwrap();
    assert_eq!(r.lines, 3, "{r:?}");
}

#[tokio::test]
async fn restore_reads_hb_dir_into_watch_times() {
    let h = setup("restore-hb");
    let bk = h.dir.path().join("bk");
    let day = bk.join("hb/2026-11-29");
    std::fs::create_dir_all(&day).unwrap();
    let now = T0 + 3_600_000;
    let c_lines = [
        format!("{{\"fr\":\"C-main\",\"ts\":{}}}", T0),
        format!("{{\"fr\":\"C-main\",\"ts\":{}}}", T0 + 900_000), // 더 늦은 것이 남는다
        format!("{{\"fr\":\"C-main\",\"ts\":{}}}", T0 + 600_000),
        format!("{{\"fr\":\"A-main\",\"ts\":{}}}", T0), // 계정 ≠ 파일
        format!("{{\"fr\":\"C-zzz\",\"ts\":{}}}", T0),  // 명부에 없는 이름
        format!("{{\"fr\":\"C-c-x8b\",\"ts\":{}}}", T0), // 하위(명부 밖 — 검토 M1)
        format!("{{\"fr\":\"C-main\",\"ts\":{}}}", T0 + 86_400_000), // 날짜 ≠ 폴더·미래
        format!("{{\"fr\":\"C-main\",\"ts\":{},\"x\":1}}", T0), // 모르는 열쇠
        "not json".to_string(),
    ];
    std::fs::write(day.join("C.jsonl"), c_lines.join("\n") + "\n").unwrap();
    std::fs::write(
        day.join("A.jsonl"),
        format!("{{\"fr\":\"A-main\",\"ts\":{}}}\n", T0 + 5),
    )
    .unwrap();
    std::fs::write(day.join("notes.txt"), "x").unwrap(); // 배치 밖
    let day2 = bk.join("hb/2026-11-28");
    std::fs::create_dir_all(&day2).unwrap();
    std::fs::write(day2.join("S.jsonl"), [0xff, 0xfe, b'\n']).unwrap(); // 못 읽음(비UTF-8) — 멈추지 않고 셈(검토 L2)
    std::fs::create_dir_all(bk.join("hb/junk")).unwrap(); // 날짜 아님
    let mut db = RelayDb::open(&h.dir.path().join("r.db")).unwrap();
    roster(&db);
    let r = db.restore_from(&bk, now, false).unwrap();
    assert_eq!((r.lines, r.hb, r.hb_bad, r.ignored), (0, 2, 7, 2), "{r:?}");
    assert_eq!(
        db.watch_seen().unwrap(),
        vec![
            ("A-main".to_string(), T0 + 5),
            ("C-main".to_string(), T0 + 900_000)
        ]
    );
    // 멱등 + 이미 더 늦은 감시 시각은 줄지 않는다
    db.note_watch("A-main", now).unwrap();
    let r = db.restore_from(&bk, now, false).unwrap();
    assert_eq!(r.hb, 2);
    assert_eq!(db.watch_seen().unwrap()[0], ("A-main".to_string(), now));
}
