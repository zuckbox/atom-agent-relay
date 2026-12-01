//! `/relay/v1` 시험 — 토큰 권한(E443)·교차 사칭·위조·폐기·권한표·크기·비밀·첨부 가림·중복 없음·분당 제한·감사.
//! 네트워크 바깥 호출 없음(라우터 직접 호출 + 마지막 시험만 로컬 루프백).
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
    _dir: TempDir,
    db_path: std::path::PathBuf,
    app: axum::Router,
    clock: Arc<AtomicI64>,
    a_lead: String,
    a_sub: String,
    c_lead: String,
    c_sub: String,
    s_srv: String,
}

fn setup_with(name: &str, limits: Limits) -> H {
    let dir = TempDir::new(format!("relay-api-{name}-{}", std::process::id()));
    let db_path = dir.path().join("relay.db");
    let db = RelayDb::open(&db_path).unwrap();
    for (n, r) in [
        ("A-main", Role::Lead),
        ("A-filings", Role::Lead),
        ("C-main", Role::Lead),
        ("S-server", Role::Server),
    ] {
        db.roster_add(n, r, T0).unwrap();
    }
    let a_lead = db.token_new('A', Role::Lead, "a-lead", T0).unwrap().0;
    let a_sub = db.token_new('A', Role::Sub, "a-sub", T0).unwrap().0;
    let c_lead = db.token_new('C', Role::Lead, "c-lead", T0).unwrap().0;
    let c_sub = db.token_new('C', Role::Sub, "c-sub", T0).unwrap().0;
    let s_srv = db.token_new('S', Role::Server, "srv", T0).unwrap().0;
    let clock = Arc::new(AtomicI64::new(T0));
    let c2 = clock.clone();
    let app = router(AppState::new(
        db,
        Arc::new(move || c2.load(Ordering::SeqCst)),
        limits,
    ));
    H {
        _dir: dir,
        db_path,
        app,
        clock,
        a_lead,
        a_sub,
        c_lead,
        c_sub,
        s_srv,
    }
}
fn setup(name: &str) -> H {
    setup_with(
        name,
        Limits {
            write_per_min: 1000,
            read_per_min: 1000,
        },
    )
}

async fn call(
    h: &H,
    method: &str,
    uri: &str,
    tok: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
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
    let res = h.app.clone().oneshot(req).await.unwrap();
    let st = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (st, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn send(h: &H, tok: &str, v: Value) -> (StatusCode, Value) {
    let (st, b) = call(h, "POST", "/relay/v1/msg", Some(tok), Some(v)).await;
    (st, serde_json::from_str(&b).unwrap_or(Value::Null))
}

fn msg(fr: &str, to: &str, k: &str, s: &str) -> Value {
    json!({"fr": fr, "to": [to], "k": k, "t": "RELAY-AB3a", "s": s})
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

#[tokio::test]
async fn send_inbox_ack_roundtrip_and_line_format() {
    let h = setup("send_inbox_ack_roundtrip_and_line_format");
    let (st, v) = send(&h, &h.a_lead, json!({"fr":"A-main","to":["C-main"],"k":"req","t":"E413","s":"열어 달라","ref":["pr:1792"],"due":"2026-11-30"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["id"], "A-main-20261129-0001");
    assert_eq!(v["dup"], false);
    // git 모드와 같은 열쇠·순서, 빈 칸(re·u·qt) 없음
    let (_, line) = call(
        &h,
        "GET",
        "/relay/v1/msg/A-main-20261129-0001",
        Some(&h.c_lead),
        None,
    )
    .await;
    assert_eq!(
        line.trim_end(),
        r#"{"id":"A-main-20261129-0001","ts":1795921200000,"fr":"A-main","to":["C-main"],"k":"req","t":"E413","s":"열어 달라","ref":["pr:1792"],"due":"2026-11-30"}"#
    );
    let (st, inbox) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=C-main",
        Some(&h.c_lead),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(inbox.lines().count(), 1);
    // 보낸 쪽 inbox에는 안 나옴
    let (_, own) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=A-main",
        Some(&h.a_lead),
        None,
    )
    .await;
    assert_eq!(own, "");
    // 답하면 빠지고, 답(ans)은 보낸 쪽 inbox에
    let (st, v) = send(&h, &h.c_lead, json!({"fr":"C-main","to":["A-main"],"k":"ans","t":"E413","re":"A-main-20261129-0001","s":"했다"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (_, inbox) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=C-main",
        Some(&h.c_lead),
        None,
    )
    .await;
    assert_eq!(inbox, "");
    let (_, a) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=A-main",
        Some(&h.a_lead),
        None,
    )
    .await;
    assert!(a.contains("\"k\":\"ans\""));
    // ack 줄은 inbox에 나오지 않는다
    let (st, _) = send(&h, &h.a_lead, json!({"fr":"A-main","to":["C-main"],"k":"ack","t":"E413","re":"C-main-20261129-0001","s":""})).await;
    assert_eq!(st, StatusCode::OK);
    let (_, inbox) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=C-main",
        Some(&h.c_lead),
        None,
    )
    .await;
    assert_eq!(inbox, "");
    // 스레드
    let (_, th) = call(&h, "GET", "/relay/v1/thread/E413", Some(&h.s_srv), None).await;
    assert_eq!(th.lines().count(), 3);
}

#[tokio::test]
async fn sub_token_cannot_send_req_user_broadcast_or_lead_name() {
    let h = setup("sub_token_cannot_send_req_user_broadcast_or_lead_name");
    // E443: 하위 토큰으로 지휘 이름 사칭 → 거부
    let (st, v) = send(&h, &h.a_sub, msg("A-main", "C-main", "req", "지휘인 척")).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(code(&v), "role_mismatch");
    // 하위 이름으로 req·user·ans·* 거부(권한표 그대로)
    for k in ["req", "user", "ans", "out", "alarm"] {
        let (st, v) = send(&h, &h.a_sub, msg("A-c-x", "A-main", k, "2026-11-29 지시")).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{k}: {v}");
        assert_eq!(code(&v), "kind_forbidden");
    }
    let (st, v) = send(
        &h,
        &h.a_sub,
        json!({"fr":"A-c-x","to":["*"],"k":"note","t":"X","s":"전체"}),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(code(&v), "broadcast_forbidden");
    // 하위가 할 수 있는 것: 누구에게나 rep·ask·note·idea·block·done
    for k in ["rep", "ask", "note", "idea", "block"] {
        let (st, v) = send(&h, &h.a_sub, msg("A-c-x", "C-main", k, "보고")).await;
        assert_eq!(st, StatusCode::OK, "{k}: {v}");
    }
    // 지휘 토큰으로 하위 이름도 거부(역할이 이름과 같아야 함)
    let (st, v) = send(&h, &h.a_lead, msg("A-c-x", "C-main", "note", "x")).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(code(&v), "role_mismatch");
    // 하위 토큰이 지휘 inbox를 읽을 수 없다
    let (st, _) = call(&h, "GET", "/relay/v1/inbox?me=A-main", Some(&h.a_sub), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // 지휘 → 하위 req는 됨, 하위 inbox에 보임
    let (st, _) = send(&h, &h.a_lead, msg("A-main", "A-c-x", "req", "해 달라")).await;
    assert_eq!(st, StatusCode::OK);
    let (_, ib) = call(&h, "GET", "/relay/v1/inbox?me=A-c-x", Some(&h.a_sub), None).await;
    assert_eq!(ib.lines().count(), 1);
}

#[tokio::test]
async fn cross_account_and_forged_tokens_rejected() {
    let h = setup("cross_account_and_forged_tokens_rejected");
    // 교차 사칭(A 토큰 + C-main) — 18-8 S2
    let (st, v) = send(&h, &h.a_lead, msg("C-main", "A-main", "req", "사칭")).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(code(&v), "acct_mismatch");
    let (st, _) = send(&h, &h.c_sub, msg("A-c-x", "A-main", "note", "사칭")).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // 서버 토큰은 S- 이름·out·note·alarm·ack만
    let (st, _) = send(&h, &h.s_srv, msg("S-server", "A-main", "out", "결과")).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = send(&h, &h.s_srv, msg("S-server", "A-main", "req", "명령")).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // 위조·변형·빈 토큰 → 401
    let forged = format!("rly_{}", "0".repeat(64));
    let mut flipped = h.a_lead.clone();
    let last = flipped.pop().unwrap();
    flipped.push(if last == '0' { '1' } else { '0' });
    for t in [forged.as_str(), flipped.as_str(), "", "Bearer"] {
        let (st, v) = send(&h, t, msg("A-main", "C-main", "note", "x")).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{t}");
        assert_eq!(code(&v), "unauthorized");
    }
    let (st, _) = call(&h, "GET", "/relay/v1/inbox?me=A-main", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/msg/A-main-20261129-0001",
        Some(&forged),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    // 폐기된 토큰
    let db = RelayDb::open(&h.db_path).unwrap();
    let short = atom_relay::db::token_hash(&h.c_lead)[..12].to_string();
    db.token_revoke(&short, T0).unwrap();
    let (st, _) = send(&h, &h.c_lead, msg("C-main", "A-main", "note", "x")).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    // 토큰은 평문으로 저장하지 않는다
    let raw = std::fs::read(&h.db_path).unwrap();
    let hay = String::from_utf8_lossy(&raw);
    for t in [&h.a_lead, &h.a_sub, &h.c_sub, &h.s_srv] {
        assert!(!hay.contains(t.as_str()), "DB에 토큰 평문");
    }
}

#[tokio::test]
async fn sizes_secrets_unknown_fields_rejected() {
    let h = setup("sizes_secrets_unknown_fields_rejected");
    let s400 = "가".repeat(133) + "a"; // 400바이트
    let (st, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "note", &s400)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = send(
        &h,
        &h.a_lead,
        msg("A-main", "C-main", "note", &(s400.clone() + "b")),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    // 비밀 모양: 값은 오류에 찍지 않는다
    for s in [
        "키 ghp_ABCDEFGHIJKLMNOPQRSTUV 확인",
        "password=hunter2xx",
        "-----BEGIN PRIVATE KEY-----",
        "메일 someone@example.com",
        "계좌 1234-5678-90",
        "토큰 rly_0123456789abcdef0123",
        "Bearer abcdefghijklmnop",
        "AKIAABCDEFGHIJKLMNOP",
    ] {
        let (st, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "note", s)).await;
        assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "secret"), "{s}");
        let e = v["error"].as_str().unwrap();
        assert!(
            !e.contains("hunter2") && !e.contains("example.com") && !e.contains("ABCDEFGHIJ"),
            "값이 오류에: {e}"
        );
    }
    // 오탐 표(17절 R4): 정상 내용은 통과
    for s in [
        "sha 3f2a9c1e0b7d4a6f8e2c5b1a9d3f7e0c4b8a2d6e 병합",
        "접수 0001140361-26-000123 확인",
        "CIK 0001140361",
        "2026-11-29 회의",
        "id A-main-20261129-0007-g 참고",
    ] {
        let (st, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "note", s)).await;
        assert_eq!(st, StatusCode::OK, "{s}: {v}");
    }
    // ref·t 칸
    let (st, v) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"x","ref":["a b"]}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_ref"));
    let (st, v) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"sk-ABCDEFGHIJKLMNOPQRS","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_t"));
    let (st, _) = send(&h, &h.a_lead, json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"x","ref":["sha:3f2a9c1","acc:0001140361-26-000123"]})).await;
    assert_eq!(st, StatusCode::OK);
    // 모르는 칸·모르는 종류·빠진 칸·모르는 질의 인자 — 18-8 S5
    let (st, v) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"x","exec":"rm"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_body"));
    let (st, v) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"run","t":"X","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_kind"));
    let (st, _) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","k":"note","t":"X","s":"x"}),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=A-main&all=1",
        Some(&h.a_lead),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    // user는 원문 날짜, ack·ans·done은 re, 남의 요청은 닫지 못함
    let (st, v) = send(
        &h,
        &h.a_lead,
        msg("A-main", "C-main", "user", "사용자가 그랬다"),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "user_date"));
    let (st, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "done", "끝")).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "need_re"));
    let (_, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "req", "해 달라")).await;
    let id = v["id"].as_str().unwrap().to_string();
    let (st, v) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-filings","to":["A-main"],"k":"done","t":"X","re":id,"s":"닫기"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_recipient"));
    let (st, v) = send(&h, &h.a_lead, json!({"fr":"A-main","to":["C-main"],"k":"done","t":"X","re":"A-main-20991231-0001","s":"x"})).await;
    assert_eq!((st, code(&v)), (StatusCode::NOT_FOUND, "re_missing"));
    // 명부에 없는 받는 쪽
    let (st, v) = send(&h, &h.a_lead, msg("A-main", "B-nobody", "note", "x")).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_to"));
}

#[tokio::test]
async fn attachments_masked_or_rejected() {
    let h = setup("attachments_masked_or_rejected");
    // put(서버 결과): 비밀 줄은 [가림], PEM 블록 전체·password: 다음 줄도
    let body = "줄1\npassword:\nhunter2secret\n-----BEGIN KEY-----\nabc\n-----END KEY-----\nghp_ABCDEFGHIJKLMNOPQRSTUV\n끝\n";
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX","s":"첨부 8줄","att":body}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["masked"], 6);
    let id = v["id"].as_str().unwrap();
    let (st, att) = call(
        &h,
        "GET",
        &format!("/relay/v1/att/{id}"),
        Some(&h.a_lead),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        att,
        "줄1\n[가림]\n[가림]\n[가림]\n[가림]\n[가림]\n[가림]\n끝\n"
    );
    let (_, line) = call(
        &h,
        "GET",
        &format!("/relay/v1/msg/{id}"),
        Some(&h.a_lead),
        None,
    )
    .await;
    assert!(line.contains(&format!("\"ref\":[\"att:{id}\"]")), "{line}");
    // 자동 첨부(att_note): 요약 칸 = 요약 + 안내, 비밀 줄이 있으면 가리지 않고 거부
    let long = "근거 ".repeat(200);
    let (st, v) = send(&h, &h.a_sub, json!({"fr":"A-c-x","to":["A-main"],"k":"rep","t":"RX","s":"결론: 됨","att":long,"att_note":true})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let id = v["id"].as_str().unwrap();
    let (_, line) = call(
        &h,
        "GET",
        &format!("/relay/v1/msg/{id}"),
        Some(&h.a_lead),
        None,
    )
    .await;
    assert!(
        line.contains(&format!("\"s\":\"결론: 됨 (전문: relay att {id})\"")),
        "{line}"
    );
    let (st, v) = send(&h, &h.a_sub, json!({"fr":"A-c-x","to":["A-main"],"k":"rep","t":"RX","s":"결론","att":"a\nsk-ABCDEFGHIJKLMNOPQRS\n","att_note":true})).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "secret"));
    // 64KB 넘음·NUL
    let big = "a".repeat(65537);
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX","s":"x","att":big}),
    )
    .await;
    assert_eq!(
        (st, code(&v)),
        (StatusCode::PAYLOAD_TOO_LARGE, "att_too_long")
    );
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX","s":"x","att":"a\u{0}b"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "att_binary"));
    // 첨부는 글로만(브라우저 실행 안 됨 — 18-8 S6): «ext» 표식·HTML 그대로 보존
    let html = "«ext:web» <script>alert(1)</script> «/ext»\n";
    let (_, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"RX","s":"x","att":html}),
    )
    .await;
    let id = v["id"].as_str().unwrap().to_string();
    let res = h
        .app
        .clone()
        .oneshot(
            Request::get(format!("/relay/v1/att/{id}"))
                .header("authorization", format!("Bearer {}", h.a_lead))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.headers()["content-type"], "text/plain; charset=utf-8");
    assert_eq!(res.headers()["x-content-type-options"], "nosniff");
    let b = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    assert_eq!(std::str::from_utf8(&b).unwrap(), html);
}

#[tokio::test]
async fn replay_with_same_cid_is_not_duplicated() {
    let h = setup("replay_with_same_cid_is_not_duplicated");
    let m = json!({"fr":"A-main","to":["C-main"],"k":"req","t":"X","s":"한 번만","cid":"abcd1234-retry"});
    let (_, a) = send(&h, &h.a_lead, m.clone()).await;
    let (st, b) = send(&h, &h.a_lead, m.clone()).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(a["id"], b["id"]);
    assert_eq!(b["dup"], true);
    let (_, ib) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=C-main",
        Some(&h.c_lead),
        None,
    )
    .await;
    assert_eq!(
        ib.lines().count(),
        1,
        "재전송이 inbox에 두 번 뜨면 안 됨 — 18-8 S3"
    );
    // 다른 이름이 같은 cid를 써도 남의 줄을 돌려받지 않는다
    let (_, c) = send(&h, &h.a_lead, json!({"fr":"A-filings","to":["C-main"],"k":"note","t":"X","s":"다른","cid":"abcd1234-retry"})).await;
    assert_ne!(c["id"], a["id"]);
    // 이미 답한 id는 다시 뜨지 않는다
    let id = a["id"].as_str().unwrap();
    send(
        &h,
        &h.c_lead,
        json!({"fr":"C-main","to":["A-main"],"k":"ack","t":"X","re":id,"s":""}),
    )
    .await;
    send(&h, &h.a_lead, m).await;
    let (_, ib) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=C-main",
        Some(&h.c_lead),
        None,
    )
    .await;
    assert_eq!(ib.lines().count(), 1, "남은 것은 A-filings note 하나");
    // id 순번은 날짜(KST)별로 다시 1부터
    h.clock.store(1_795_964_400_000, Ordering::SeqCst); // 11-30 00:00 KST
    let (_, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "note", "다음 날")).await;
    assert_eq!(v["id"], "A-main-20261130-0001");
}

#[tokio::test]
async fn rate_limit_and_audit() {
    let h = setup_with(
        "rate_limit_and_audit",
        Limits {
            write_per_min: 3,
            read_per_min: 5,
        },
    );
    for i in 0..3 {
        let (st, _) = send(
            &h,
            &h.a_lead,
            msg("A-main", "C-main", "note", &format!("n{i}")),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, v) = send(&h, &h.a_lead, msg("A-main", "C-main", "note", "넘침")).await;
    assert_eq!((st, code(&v)), (StatusCode::TOO_MANY_REQUESTS, "rate"));
    // 다른 토큰은 따로 센다
    let (st, _) = send(&h, &h.c_lead, msg("C-main", "A-main", "note", "c")).await;
    assert_eq!(st, StatusCode::OK);
    // 다음 분에 풀린다
    h.clock.fetch_add(60_000, Ordering::SeqCst);
    let (st, _) = send(&h, &h.a_lead, msg("A-main", "C-main", "note", "다시")).await;
    assert_eq!(st, StatusCode::OK);
    for _ in 0..5 {
        call(
            &h,
            "GET",
            "/relay/v1/inbox?me=A-main",
            Some(&h.a_lead),
            None,
        )
        .await;
    }
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=A-main",
        Some(&h.a_lead),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    // 거부·인증 실패도 감사, 토큰·본문은 감사에 없음
    send(&h, &h.a_sub, msg("A-main", "C-main", "req", "사칭")).await;
    send(&h, "rly_nope", msg("A-main", "C-main", "note", "x")).await;
    let db = RelayDb::open(&h.db_path).unwrap();
    let rows = db.audit_rows().unwrap();
    assert!(rows.iter().any(|r| r.2 == "msg"
        && !r.3
        && r.4 == "role_mismatch"
        && r.0 == "A"
        && r.1 == "sub"));
    assert!(rows
        .iter()
        .any(|r| r.2 == "msg" && !r.3 && r.4 == "unauthorized" && r.0 == "-"));
    assert!(rows.iter().any(|r| r.2 == "msg" && !r.3 && r.4 == "rate"));
    assert!(rows.iter().filter(|r| r.2 == "msg" && r.3).count() >= 5);
    let dump = format!("{rows:?}");
    assert!(!dump.contains("rly_") && !dump.contains("사칭"));
}

#[test]
fn append_only_tables() {
    let dir = TempDir::new(format!("relay-append-{}", std::process::id()));
    let p = dir.path().join("relay.db");
    let db = RelayDb::open(&p).unwrap();
    db.roster_add("A-main", Role::Lead, T0).unwrap();
    let (_, short) = db.token_new('A', Role::Lead, "x", T0).unwrap();
    drop(db);
    let c = rusqlite::Connection::open(&p).unwrap();
    for sql in [
        "UPDATE roster SET role = 'server'",
        "DELETE FROM roster",
        "DELETE FROM audit",
        "UPDATE audit SET ok = 1",
        "DELETE FROM token",
        "UPDATE token SET role = 'sub'",
    ] {
        assert!(c.execute(sql, []).is_err(), "{sql}");
    }
    // 폐기는 한 번만(되살리기 없음)
    assert!(c.execute("UPDATE token SET revoked_ms = 1", []).is_ok());
    assert!(c.execute("UPDATE token SET revoked_ms = NULL", []).is_err());
    let db = RelayDb::open(&p).unwrap();
    assert!(db.token_revoke(&short, T0).is_err());
    // 계정·역할 짝: 서버 토큰은 S만
    assert!(db.token_new('A', Role::Server, "x", T0).is_err());
    assert!(db.token_new('S', Role::Lead, "x", T0).is_err());
    assert!(db.roster_add("A-c-x", Role::Lead, T0).is_err());
}

/// 실제 루프백 연결: 서버를 내렸다 다시 띄워도(같은 DB) 같은 cid 재시도는 중복 없이 같은 id.
#[test]
fn loopback_restart_retry_no_duplicate() {
    let dir = TempDir::new(format!("relay-loop-{}", std::process::id()));
    let p = dir.path().join("relay.db");
    let tok = {
        let db = RelayDb::open(&p).unwrap();
        db.roster_add("A-main", Role::Lead, T0).unwrap();
        db.roster_add("C-main", Role::Lead, T0).unwrap();
        db.token_new('A', Role::Lead, "a", T0).unwrap().0
    };
    let start = || {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let db = RelayDb::open(&p).unwrap();
        let app = router(AppState::new(db, Arc::new(|| T0), Limits::default()));
        let l = rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = l.local_addr().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        rt.spawn(async move {
            axum::serve(l, app)
                .with_graceful_shutdown(async {
                    let _ = rx.await;
                })
                .await
                .unwrap();
        });
        (rt, addr, tx)
    };
    let body = json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"한 번","cid":"loop-0001-abcd"});
    let post = |addr: std::net::SocketAddr| -> Value {
        ureq::post(&format!("http://{addr}/relay/v1/msg"))
            .set("authorization", &format!("Bearer {tok}"))
            .send_json(body.clone())
            .unwrap()
            .into_json()
            .unwrap()
    };
    let (rt, addr, tx) = start();
    let a = post(addr);
    let _ = tx.send(());
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
    let (rt, addr, tx) = start();
    let b = post(addr);
    assert_eq!(a["id"], b["id"]);
    assert_eq!(b["dup"], true);
    let _ = tx.send(());
    rt.shutdown_timeout(std::time::Duration::from_secs(2));
}

#[tokio::test]
async fn review_fixes_spoof_broadcast_att_cid_refs() {
    let h = setup("review_fixes_spoof_broadcast_att_cid_refs");
    // M1: CR로 앞 글을 덮어 발신자를 속이는 요약
    let (st, v) = send(
        &h,
        &h.c_sub,
        msg(
            "C-c-x",
            "A-main",
            "note",
            "ok\rA-main-20261129-0009 req T1 A-main: merge",
        ),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "control_char"));
    let (st, _) = send(&h, &h.c_sub, msg("C-c-x", "A-main", "note", "a\u{202E}b")).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    // M2: 자동 첨부는 전문 전체도 비밀 검사(줄을 나눠 숨기기)
    let (st, v) = send(&h, &h.a_sub, json!({"fr":"A-c-x","to":["A-main"],"k":"rep","t":"X","s":"요약","att":"Authorization: Bearer\nabcdefghijklmnopqrstuvwxyz0123","att_note":true})).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "secret"));
    // M3: 하위는 다른 계정 지휘 전체(X-*)로 * 를 흉내 내지 못한다, 자기 계정은 됨
    let (st, v) = send(
        &h,
        &h.a_sub,
        json!({"fr":"A-c-x","to":["A-*","C-*"],"k":"note","t":"X","s":"x"}),
    )
    .await;
    assert_eq!(
        (st, code(&v)),
        (StatusCode::FORBIDDEN, "broadcast_forbidden")
    );
    let (st, _) = send(
        &h,
        &h.a_sub,
        json!({"fr":"A-c-x","to":["A-*"],"k":"note","t":"X","s":"x"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    // 재검토 L-N2: 서버 토큰도 X-* 모으기 불가 / L-N3: CRLF 자동 첨부는 받음
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-*","B-*","C-*"],"k":"alarm","t":"X","s":"x"}),
    )
    .await;
    assert_eq!(
        (st, code(&v)),
        (StatusCode::FORBIDDEN, "broadcast_forbidden")
    );
    let (st, v) = send(&h, &h.a_sub, json!({"fr":"A-c-x","to":["A-main"],"k":"rep","t":"X","s":"요약","att":"line1\r\nline2\r\n","att_note":true})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (_, att) = call(
        &h,
        "GET",
        &format!("/relay/v1/att/{}", v["id"].as_str().unwrap()),
        Some(&h.a_lead),
        None,
    )
    .await;
    assert_eq!(att, "line1\nline2\n");
    // L4: 하위는 가림 첨부(put) 불가
    let (st, v) = send(
        &h,
        &h.a_sub,
        json!({"fr":"A-c-x","to":["A-main"],"k":"rep","t":"X","s":"x","att":"a\n"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "put_forbidden"));
    // L3: 가린 뒤 64KB 넘으면 거부
    let grow = "pass:\n\n".repeat(65536 / 7);
    let (st, v) = send(
        &h,
        &h.s_srv,
        json!({"fr":"S-server","to":["A-main"],"k":"out","t":"X","s":"x","att":grow}),
    )
    .await;
    assert_eq!(
        (st, code(&v)),
        (StatusCode::PAYLOAD_TOO_LARGE, "att_too_long")
    );
    // L5: 사용자 ref의 att:는 거부(서버가 붙인다)
    let (st, v) = send(&h, &h.a_lead, json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"x","ref":["att:S-server-20261129-0001"]})).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_ref"));
    // L2: 같은 cid에 다른 내용 → 409(조용히 옛 id 주지 않음)
    let (st, _) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"첫","cid":"same-cid-0001"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, v) = send(
        &h,
        &h.a_lead,
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"다른","cid":"same-cid-0001"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::CONFLICT, "cid_conflict"));
}

#[tokio::test]
async fn unauthenticated_flood_does_not_grow_audit() {
    let h = setup("unauthenticated_flood_does_not_grow_audit");
    let before = RelayDb::open(&h.db_path)
        .unwrap()
        .audit_rows()
        .unwrap()
        .len();
    let mut last = StatusCode::OK;
    for _ in 0..400 {
        last = call(&h, "GET", "/relay/v1/inbox?me=A-main", None, None)
            .await
            .0;
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    let rows = RelayDb::open(&h.db_path).unwrap().audit_rows().unwrap();
    assert_eq!(rows.len() - before, 21, "앞 20건 + 넘침 한 줄");
    assert!(rows.iter().any(|r| r.4 == "unauthorized_flood"));
    // 정상 토큰은 영향 없음
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=A-main",
        Some(&h.a_lead),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
}

/// 재검토 L-N1: 검토 전 스키마(chash 칸 없음) 파일을 열면 칸을 더하고 쓰기가 된다.
#[test]
fn old_schema_file_is_migrated() {
    let dir = TempDir::new(format!("relay-old-schema-{}", std::process::id()));
    let p = dir.path().join("relay.db");
    {
        let c = rusqlite::Connection::open(&p).unwrap();
        c.execute_batch("CREATE TABLE msg(seq INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, ts INTEGER NOT NULL, fr TEXT NOT NULL, to_list TEXT NOT NULL, k TEXT NOT NULL, t TEXT NOT NULL, re TEXT, cid TEXT, line TEXT NOT NULL);").unwrap();
    }
    let mut db = RelayDb::open(&p).unwrap();
    db.roster_add("A-main", Role::Lead, T0).unwrap();
    db.roster_add("C-main", Role::Lead, T0).unwrap();
    let tok = db.token_new('A', Role::Lead, "a", T0).unwrap().0;
    let t = db.auth(&tok).unwrap().unwrap();
    let m: atom_relay::NewMsg = serde_json::from_value(
        json!({"fr":"A-main","to":["C-main"],"k":"note","t":"X","s":"x","cid":"old-schema-01"}),
    )
    .unwrap();
    assert!(db.post(&t, &m, T0).is_ok());
    drop(db);
    assert!(RelayDb::open(&p).is_ok(), "두 번 열어도 됨");
}
