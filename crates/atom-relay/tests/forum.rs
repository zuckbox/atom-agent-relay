//! 토론방·주제(`/relay/v1/forum`·`/topic`, AB3b) 시험 — 권한표(지휘·하위 토큰)·위조 토큰·교차 사칭·상한·비밀·첨부 칸·
//! 가림(blind)·닫힌 방·재전송 중복 없음·초대/차례 note·git 모드와 같은 줄 꼴·백업 내보내기·추가 전용·감사.
//! 네트워크 바깥 호출 없음(라우터 직접 호출).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::{router, AppState, Limits, RelayDb, Role, View};
use relay_testutil::TempDir;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const T0: i64 = 1_795_921_200_000; // 2026-11-29 12:00 KST

struct H {
    _dir: TempDir,
    db_path: std::path::PathBuf,
    app: axum::Router,
    a_lead: String,
    a_sub: String,
    c_lead: String,
    c_sub: String,
    s_srv: String,
}

fn setup_with(name: &str, limits: Limits) -> H {
    let dir = TempDir::new(format!("relay-forum-{name}-{}", std::process::id()));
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
    let app = router(AppState::new(db, Arc::new(|| T0), limits));
    H {
        _dir: dir,
        db_path,
        app,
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
    let bytes = axum::body::to_bytes(res.into_body(), 4 << 20)
        .await
        .unwrap();
    (st, String::from_utf8(bytes.to_vec()).unwrap())
}

async fn post(h: &H, tok: &str, uri: &str, v: Value) -> (StatusCode, Value) {
    let (st, b) = call(h, "POST", uri, Some(tok), Some(v)).await;
    (st, serde_json::from_str(&b).unwrap_or(Value::Null))
}

fn code(v: &Value) -> &str {
    v["code"].as_str().unwrap_or("")
}

/// 주제 `T-relay`·방 `D-20261129-01` 범위로 받은 파일을 합친 것(경로 → 내용 — 방 범위가 글 전부라 뒤에 덮는다).
async fn files(h: &H, tok: &str) -> std::collections::BTreeMap<String, String> {
    let mut f = files_q(h, tok, "?topic=T-relay").await;
    f.extend(files_q(h, tok, "?room=D-20261129-01").await);
    f
}

/// 내보낸 파일(경로 → 내용) — 범위 질의 그대로.
async fn files_q(h: &H, tok: &str, q: &str) -> std::collections::BTreeMap<String, String> {
    let (st, b) = call(
        h,
        "GET",
        &format!("/relay/v1/forum/files{q}"),
        Some(tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    b.lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            (
                v["p"].as_str().unwrap().to_string(),
                v["b"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

/// 주제 T-relay + 방 하나(진행 A-main, 참가 C-main·C-c-x, 가림 C-c-rev).
async fn room(h: &H) -> String {
    let (st, v) = post(
        h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-relay","s":"Relay 개선"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"inbox 창 기본값은?","goal":"기본값 확정","who":["C-main","C-c-x"],"blind":["C-c-rev"],"rounds":2,"topic":"T-relay","ref":["docs/a.md"]}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    v["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn roundtrip_line_format_same_as_git_mode_and_invite_note() {
    let h = setup("roundtrip");
    let d = room(&h).await;
    assert_eq!(d, "D-20261129-01");
    let (st, v) = post(
        &h,
        &h.c_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-main","k":"prop","s":"문제: 무응답","c":"14일 유지"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["sub"], "p001");
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":"요약 1\n둘째 줄","st":"converging","nx":["C-c-x"],"rd":4}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(
        (v["sub"].as_str(), v["n"].as_u64()),
        (Some("p002"), Some(1))
    );
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/dec"),
        json!({"fr":"A-main","s":"결론: 14일","ref":["pr:1810"]}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-main","s":"① 결정: 14일","ow":"C-main"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(
        (v["sub"].as_str(), v["n"].as_u64()),
        (Some("l002"), Some(1))
    );
    let (st, v) = post(
        &h,
        &h.c_sub,
        "/relay/v1/topic/T-relay/ask",
        json!({"fr":"C-c-zz","k":"obj","s":"실측이 바뀜","ref":["docs/y.md"]}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");

    let f = files(&h, &h.a_lead).await;
    // git 모드(tools/relay/relay w_forum_*·w_topic_*)와 같은 열쇠·순서·파일 배치
    assert_eq!(
        f["forum/D-20261129-01/meta.json"],
        "{\"id\":\"D-20261129-01\",\"ts\":1795921200000,\"fr\":\"A-main\",\"q\":\"inbox 창 기본값은?\",\"goal\":\"기본값 확정\",\"mod\":\"A-main\",\"who\":[\"C-main\",\"C-c-x\"],\"blind\":[\"C-c-rev\"],\"rounds\":2,\"topic\":\"T-relay\",\"ref\":[\"docs/a.md\"]}\n"
    );
    assert_eq!(
        f["forum/D-20261129-01/posts.jsonl"],
        concat!(
            "{\"id\":\"p001\",\"ts\":1795921200000,\"fr\":\"C-main\",\"k\":\"prop\",\"s\":\"문제: 무응답\",\"c\":\"14일 유지\"}\n",
            "{\"id\":\"p002\",\"ts\":1795921200000,\"fr\":\"A-main\",\"k\":\"sum\",\"n\":1,\"st\":\"converging\",\"rd\":4,\"nx\":[\"C-c-x\"]}\n",
            "{\"id\":\"p003\",\"ts\":1795921200000,\"fr\":\"A-main\",\"k\":\"dec\",\"ref\":[\"pr:1810\"]}\n",
        )
    );
    assert_eq!(f["forum/D-20261129-01/sum-1.md"], "요약 1\n둘째 줄\n");
    assert_eq!(f["forum/D-20261129-01/dec.md"], "결론: 14일\n");
    assert_eq!(
        f["topic/T-relay/meta.json"],
        "{\"id\":\"T-relay\",\"ts\":1795921200000,\"fr\":\"A-main\",\"s\":\"Relay 개선\",\"ow\":\"A-main\"}\n"
    );
    assert_eq!(
        f["topic/T-relay/log.jsonl"],
        concat!(
            "{\"id\":\"l001\",\"ts\":1795921200000,\"fr\":\"A-main\",\"k\":\"room\",\"d\":\"D-20261129-01\",\"s\":\"inbox 창 기본값은?\"}\n",
            "{\"id\":\"l002\",\"ts\":1795921200000,\"fr\":\"A-main\",\"k\":\"sum\",\"n\":1,\"ow\":\"C-main\"}\n",
            "{\"id\":\"l003\",\"ts\":1795921200000,\"fr\":\"C-c-zz\",\"k\":\"obj\",\"s\":\"실측이 바뀜\",\"ref\":[\"docs/y.md\"]}\n",
        )
    );
    assert_eq!(f["topic/T-relay/summary-1.md"], "① 결정: 14일\n");
    assert!(f["roster.toml"].contains("name = \"A-main\"\nrole = \"lead\""));
    // 초대·차례는 작업 메시지 note(t = 방 id) — 받는 쪽 inbox에 한 줄씩
    let (_, ib) = call(&h, "GET", "/relay/v1/inbox?me=C-c-x", Some(&h.c_sub), None).await;
    let lines: Vec<&str> = ib.lines().collect();
    assert_eq!(lines.len(), 2, "{ib}");
    assert!(lines[0].contains(
        "\"k\":\"note\",\"t\":\"D-20261129-01\",\"s\":\"토론방 초대 — relay forum D-20261129-01\""
    ));
    assert!(lines[1].contains("토론 차례 — relay forum D-20261129-01"));
    let (_, ib) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=C-c-rev",
        Some(&h.c_sub),
        None,
    )
    .await;
    assert_eq!(ib.lines().count(), 1, "가림 참가자도 초대: {ib}");
    let (_, ib) = call(
        &h,
        "GET",
        "/relay/v1/inbox?me=A-main",
        Some(&h.a_lead),
        None,
    )
    .await;
    assert!(
        !ib.contains("토론방 초대"),
        "만든 쪽에는 초대가 가지 않는다"
    );
    // 담당이 C-main으로 바뀌었다
    assert_eq!(
        RelayDb::open(&h.db_path)
            .unwrap()
            .topic_owner("T-relay")
            .unwrap()
            .as_deref(),
        Some("C-main")
    );
}

#[tokio::test]
async fn permission_table_lead_and_sub_tokens() {
    let h = setup("perm");
    // 하위 토큰은 주제·방 만들기 못 함(15-5)
    let (st, v) = post(
        &h,
        &h.a_sub,
        "/relay/v1/topic",
        json!({"fr":"A-c-x","id":"T-x","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "lead_only"));
    let (st, v) = post(
        &h,
        &h.s_srv,
        "/relay/v1/topic",
        json!({"fr":"S-server","id":"T-x","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "lead_only"));
    let d = room(&h).await;
    let (st, v) = post(
        &h,
        &h.c_sub,
        "/relay/v1/forum",
        json!({"fr":"C-c-x","q":"q","goal":"g","who":["C-main"],"topic":"T-relay"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "lead_only"));
    // 하위 토큰으로 지휘 이름(E443)·다른 계정 토큰으로 이름(교차 사칭)
    let (st, v) = post(
        &h,
        &h.a_sub,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "role_mismatch"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-main","k":"q","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "acct_mismatch"));
    // sum·dec는 진행자만(같은 지휘라도)
    let (st, v) = post(
        &h,
        &h.c_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"C-main","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_mod"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/dec"),
        json!({"fr":"A-filings","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_mod"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"C-c-x","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "lead_only"));
    // 글은 초대받은 참가자만(하위 포함), 초대 밖은 지휘라도 못 씀
    let (st, v) = post(
        &h,
        &h.c_sub,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-c-x","k":"q","s":"질문"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        &h,
        &h.c_sub,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-c-zz","k":"q","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_invited"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"A-filings","k":"q","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_invited"));
    let (st, v) = post(
        &h,
        &h.s_srv,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"S-server","k":"q","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_invited"));
    // sum·dec는 post로 못 씀
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"A-main","k":"sum","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_kind"));
    // 주제 재검토 요청은 누구나(초대 없이 — 다른 계정 하위도), 주제 요약은 담당·그 주제 방 진행자만
    let (st, v) = post(
        &h,
        &h.a_sub,
        "/relay/v1/topic/T-relay/ask",
        json!({"fr":"A-c-y","k":"q","s":"다시 보자"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        &h,
        &h.a_sub,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-c-y","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "lead_only"));
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_owner"));
    // 다른 계정 지휘가 진행하는 방이 그 주제에 있으면 그 진행자는 주제 요약을 쓴다(15-7)
    let (st, v) = post(&h, &h.a_lead, "/relay/v1/forum", json!({"fr":"A-main","q":"둘째?","goal":"g","mod":"C-main","who":["A-main"],"topic":"T-relay"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"진행자 판"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    // 진행자·담당은 명부의 지휘
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"q","goal":"g","mod":"A-c-x","who":["A-main"],"topic":"T-relay"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_mod"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-y","s":"x","ow":"S-server"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_owner"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"q","goal":"g","who":["A-nobody"],"topic":"T-relay"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_who"));
}

#[tokio::test]
async fn forged_revoked_and_missing_tokens_rejected_and_audited() {
    let h = setup("forged");
    let forged = format!("rly_{}", "0".repeat(64));
    for uri in ["/relay/v1/topic", "/relay/v1/forum"] {
        let (st, v) = post(&h, &forged, uri, json!({"fr":"A-main","id":"T-x","s":"x"})).await;
        assert_eq!(
            (st, code(&v)),
            (StatusCode::UNAUTHORIZED, "unauthorized"),
            "{uri}"
        );
    }
    let (st, _) = call(&h, "GET", "/relay/v1/forum/files", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let (st, _) = call(&h, "GET", "/relay/v1/forum/files", Some(&forged), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    // 폐기된 토큰
    let db = RelayDb::open(&h.db_path).unwrap();
    let (tok, short) = db.token_new('A', Role::Lead, "gone", T0).unwrap();
    db.token_revoke(&short, T0).unwrap();
    drop(db);
    let (st, _) = post(
        &h,
        &tok,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-x","s":"x"}),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    let rows = RelayDb::open(&h.db_path).unwrap().audit_rows().unwrap();
    assert!(rows
        .iter()
        .any(|r| r.2 == "topic_new" && !r.3 && r.4 == "unauthorized"));
    assert!(!format!("{rows:?}").contains("rly_"));
}

#[tokio::test]
async fn sizes_secrets_attachment_and_unknown_fields_rejected() {
    let h = setup("sizes");
    let d = room(&h).await;
    let p = format!("/relay/v1/forum/{d}/post");
    // 글 1,500바이트(15-2)
    let ok = "가".repeat(500); // 1,500바이트
    let (st, v) = post(&h, &h.c_sub, &p, json!({"fr":"C-c-x","k":"q","s":ok})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":format!("{ok}a")}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    // 글 + 결론 합 1,500
    let (st, v) = post(
        &h,
        &h.c_lead,
        &p,
        json!({"fr":"C-main","k":"prop","s":format!("{}z", "가".repeat(333)),"c":"나".repeat(167)}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    // 요약·결론 2KB, 주제 요약 3KB, 질문·목표·설명 400B
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":"가".repeat(683)}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    let (st, _) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":format!("{}zz", "가".repeat(682))}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-main","s":format!("{}z", "가".repeat(1024))}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    let (st, v) = post(&h, &h.a_lead, "/relay/v1/forum", json!({"fr":"A-main","q":format!("{}zz", "가".repeat(133)),"goal":"g","who":["C-main"],"topic":"T-relay"})).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-z","s":format!("{}zz", "가".repeat(133))}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "too_long"));
    // 비밀 모양 — 값은 오류에 찍지 않는다(글·결론·요약·주제 이름·ref)
    for (uri, tok, body) in [
        (
            p.clone(),
            &h.c_sub,
            json!({"fr":"C-c-x","k":"q","s":"password=hunter2xx"}),
        ),
        (
            p.clone(),
            &h.c_lead,
            json!({"fr":"C-main","k":"prop","s":"x","c":"ghp_abcdefghijklmnop1234"}),
        ),
        (
            format!("/relay/v1/forum/{d}/sum"),
            &h.a_lead,
            json!({"fr":"A-main","s":"계좌 1234-5678-90"}),
        ),
        (
            format!("/relay/v1/forum/{d}/dec"),
            &h.a_lead,
            json!({"fr":"A-main","s":"메일 someone@example.com"}),
        ),
        (
            "/relay/v1/topic/T-relay/sum".to_string(),
            &h.a_lead,
            json!({"fr":"A-main","s":"-----BEGIN PRIVATE KEY-----"}),
        ),
        (
            "/relay/v1/topic/T-relay/ask".to_string(),
            &h.c_sub,
            json!({"fr":"C-c-x","k":"obj","s":"x","ref":["sk-abcdefghijklmnopqrstu"]}),
        ),
        (
            p.clone(),
            &h.c_sub,
            json!({"fr":"C-c-x","k":"q","s":"세션 session_01ABCDEFGHIJ"}),
        ),
    ] {
        let (st, b) = call(&h, "POST", &uri, Some(tok), Some(body)).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{uri} {b}");
        assert!(b.contains("\"code\":\"secret\""), "{b}");
        for leak in [
            "hunter2",
            "ghp_",
            "1234-5678",
            "someone@",
            "BEGIN",
            "sk-abc",
            "session_01",
        ] {
            assert!(!b.contains(leak), "값이 새면 안 됨: {b}");
        }
    }
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-ghp-abcdefghijklmnop1234","s":"x"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "주제 이름 모양 자체는 비밀 아님: {v}");
    // 제어 문자(CR·방향 제어)
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"ok\rA-main dec"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "control_char"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"x\u{202e}y"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "control_char"));
    // 첨부 칸 없음(토론 글은 문서 위치만 — 15-2), 모르는 칸 거부
    for body in [
        json!({"fr":"C-c-x","k":"q","s":"x","att":"본문"}),
        json!({"fr":"C-c-x","k":"q","s":"x","att_note":true}),
        json!({"fr":"C-c-x","k":"q","s":"x","run":"sh"}),
        json!({"fr":"C-c-x","k":"q","s":"x","st":"decided"}),
    ] {
        let (st, v) = post(&h, &h.c_sub, &p, body).await;
        assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_body"));
    }
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-q","s":"x","admin":true}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_body"));
    let (st, _) = call(
        &h,
        "GET",
        "/relay/v1/forum/files?me=C-c-x",
        Some(&h.c_sub),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "files 모르는 질의 인자");
    // 형식: 주제·방 id·re·ref·종류·pos·evid·obj
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"relay","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_topic"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        "/relay/v1/forum/D-x/post",
        json!({"fr":"C-c-x","k":"q","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_room"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        "/relay/v1/forum/D-20261129-77/post",
        json!({"fr":"C-c-x","k":"q","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::NOT_FOUND, "no_room"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"x","re":"p099"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_re"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"evid","s":"실측"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "need_ref"));
    let (st, v) = post(&h, &h.c_sub, &p, json!({"fr":"C-c-x","k":"obj","s":"반대"})).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "need_ref"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"pos","s":"좋아요"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_pos"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"?","c":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_claim"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"?","ref":["a b"]}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_ref"));
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"?","qt":2}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_flag"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"q","goal":"g","who":["C-main"],"topic":"T-relay","rounds":0}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_rounds"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"q","goal":"g","who":["C-main"],"topic":"T-none"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "no_topic"));
    let (st, v) = post(&h, &h.a_lead, "/relay/v1/forum", json!({"fr":"A-main","q":"q","goal":"g","who":["C-main"],"blind":["A-main"],"topic":"T-relay"})).await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_blind"));
    let many: Vec<String> = (0..16).map(|i| format!("C-c-p{i}")).collect();
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"q","goal":"g","who":many,"topic":"T-relay"}),
    )
    .await;
    assert_eq!(
        (st, code(&v)),
        (StatusCode::BAD_REQUEST, "bad_who"),
        "진행자 포함 17명"
    );
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-relay","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::CONFLICT, "exists"));
}

#[tokio::test]
async fn closed_rooms_and_state_changes() {
    let h = setup("closed");
    let d = room(&h).await;
    let p = format!("/relay/v1/forum/{d}/post");
    let s = format!("/relay/v1/forum/{d}/sum");
    for st in ["parked", "dropped"] {
        let (c, _) = post(&h, &h.a_lead, &s, json!({"fr":"A-main","s":"닫음","st":st})).await;
        assert_eq!(c, StatusCode::OK);
        let (c, v) = post(&h, &h.c_sub, &p, json!({"fr":"C-c-x","k":"q","s":"?"})).await;
        assert_eq!((c, code(&v)), (StatusCode::CONFLICT, "closed"), "{st}");
    }
    let (c, v) = post(
        &h,
        &h.a_lead,
        &s,
        json!({"fr":"A-main","s":"x","st":"decided"}),
    )
    .await;
    assert_eq!((c, code(&v)), (StatusCode::BAD_REQUEST, "bad_state"));
    let (c, _) = post(
        &h,
        &h.a_lead,
        &s,
        json!({"fr":"A-main","s":"재개","st":"open","rd":5}),
    )
    .await;
    assert_eq!(c, StatusCode::OK);
    let rs = RelayDb::open(&h.db_path)
        .unwrap()
        .room_state(&d)
        .unwrap()
        .unwrap();
    assert_eq!((rs.st.as_str(), rs.rounds, rs.last_sum), ("open", 5, 3));
    let (c, _) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"재개 뒤"}),
    )
    .await;
    assert_eq!(c, StatusCode::OK);
    let (c, _) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/dec"),
        json!({"fr":"A-main","s":"결론"}),
    )
    .await;
    assert_eq!(c, StatusCode::OK);
    let (c, v) = post(&h, &h.c_sub, &p, json!({"fr":"C-c-x","k":"q","s":"?"})).await;
    assert_eq!((c, code(&v)), (StatusCode::CONFLICT, "closed"));
    let (c, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/dec"),
        json!({"fr":"A-main","s":"다시"}),
    )
    .await;
    assert_eq!((c, code(&v)), (StatusCode::CONFLICT, "closed"));
    let (c, v) = post(&h, &h.a_lead, &s, json!({"fr":"A-main","s":"결정 뒤 요약"})).await;
    assert_eq!((c, code(&v)), (StatusCode::CONFLICT, "closed"));
    // 다음 방은 prev로 잇는다(결정된 방이 있어야)
    let (c, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"다음?","goal":"g","who":["C-main"],"topic":"T-relay","prev":d}),
    )
    .await;
    assert_eq!(c, StatusCode::OK, "{v}");
    assert_eq!(v["id"], "D-20261129-02");
    let (c, v) = post(&h, &h.a_lead, "/relay/v1/forum", json!({"fr":"A-main","q":"q","goal":"g","who":["C-main"],"topic":"T-relay","prev":"D-20261129-09"})).await;
    assert_eq!((c, code(&v)), (StatusCode::BAD_REQUEST, "bad_prev"));
}

#[tokio::test]
async fn blind_claim_hidden_from_tokens_that_can_use_the_blind_name() {
    let h = setup("blind");
    let d = room(&h).await; // 가림 C-c-rev
    post(
        &h,
        &h.c_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-main","k":"prop","s":"문제","c":"숨길 결론"}),
    )
    .await;
    let key = format!("forum/{d}/posts.jsonl");
    // C 하위 토큰은 C-c-rev 이름을 쓸 수 있으므로 C-c-x로 물어도 가린다
    let f = files(&h, &h.c_sub).await;
    assert!(
        !f[&key].contains("숨길 결론") && f[&key].contains("\"c\":\"⟨가림⟩\""),
        "{}",
        f[&key]
    );
    // 다른 역할·다른 계정 토큰에는 보인다
    for t in [&h.c_lead, &h.a_sub, &h.a_lead, &h.s_srv] {
        assert!(files(&h, t).await[&key].contains("숨길 결론"));
    }
    // 백업은 가리지 않는다(git 모드와 같다 — 표시만 가림)
    let db = RelayDb::open(&h.db_path).unwrap();
    let bk: std::collections::BTreeMap<_, _> =
        db.forum_files(View::Backup).unwrap().into_iter().collect();
    assert!(bk[&key].contains("숨길 결론") && !bk.contains_key("roster.toml"));
    drop(db);
    // 가림 참가자가 첫 obj를 쓰면 보인다
    let (st, v) = post(
        &h,
        &h.c_sub,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-c-rev","k":"obj","s":"반대 근거","re":"p001"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(files(&h, &h.c_sub).await[&key].contains("숨길 결론"));
}

#[tokio::test]
async fn replay_same_cid_not_duplicated_and_conflict_rejected() {
    let h = setup("replay");
    let d = room(&h).await;
    let p = format!("/relay/v1/forum/{d}/post");
    let body = json!({"fr":"C-c-x","k":"q","s":"한 번만","cid":"fr-retry-0001"});
    let (_, a) = post(&h, &h.c_sub, &p, body.clone()).await;
    let (st, b) = post(&h, &h.c_sub, &p, body).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        (a["sub"].as_str(), a["dup"].as_bool()),
        (Some("p001"), Some(false))
    );
    assert_eq!(
        (b["sub"].as_str(), b["dup"].as_bool()),
        (Some("p001"), Some(true))
    );
    // 같은 cid, 다른 내용 → 409(새 글이 사라진 줄 모르게)
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"다른 내용","cid":"fr-retry-0001"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::CONFLICT, "cid_conflict"));
    // 방 만들기·요약·주제 쓰기도 재전송에 한 번만(초대 note도 한 번만)
    let mk = json!({"fr":"A-main","q":"재전송?","goal":"g","who":["C-c-y"],"topic":"T-relay","cid":"room-retry-01"});
    let (_, r1) = post(&h, &h.a_lead, "/relay/v1/forum", mk.clone()).await;
    let (_, r2) = post(&h, &h.a_lead, "/relay/v1/forum", mk).await;
    assert_eq!(
        (r1["id"].clone(), r2["dup"].as_bool()),
        (r2["id"].clone(), Some(true))
    );
    let (_, ib) = call(&h, "GET", "/relay/v1/inbox?me=C-c-y", Some(&h.c_sub), None).await;
    assert_eq!(ib.lines().count(), 1, "초대 한 번: {ib}");
    let sm = json!({"fr":"A-main","s":"요약","nx":["C-c-x"],"cid":"sum-retry-01"});
    let (_, s1) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        sm.clone(),
    )
    .await;
    let (_, s2) = post(&h, &h.a_lead, &format!("/relay/v1/forum/{d}/sum"), sm).await;
    assert_eq!(
        (s1["n"].clone(), s2["dup"].as_bool()),
        (s2["n"].clone(), Some(true))
    );
    let ts = json!({"fr":"A-main","s":"판","cid":"tsum-retry-01"});
    post(&h, &h.a_lead, "/relay/v1/topic/T-relay/sum", ts.clone()).await;
    let (_, t2) = post(&h, &h.a_lead, "/relay/v1/topic/T-relay/sum", ts).await;
    assert_eq!(
        (t2["n"].as_u64(), t2["dup"].as_bool()),
        (Some(1), Some(true))
    );
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/ask",
        json!({"fr":"A-main","k":"q","s":"판","cid":"tsum-retry-01"}),
    )
    .await;
    assert_eq!(
        (st, code(&v)),
        (StatusCode::CONFLICT, "cid_conflict"),
        "같은 cid 다른 동작"
    );
    let f = files(&h, &h.a_lead).await;
    assert_eq!(
        f[&format!("forum/{d}/posts.jsonl")]
            .matches("한 번만")
            .count(),
        1
    );
    assert_eq!(
        f[&format!("forum/{d}/posts.jsonl")]
            .matches("\"k\":\"sum\"")
            .count(),
        1
    );
    assert_eq!(
        f["topic/T-relay/log.jsonl"]
            .matches("\"k\":\"sum\"")
            .count(),
        1
    );
    let (st, v) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"x","cid":"bad cid"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_cid"));
}

#[tokio::test]
async fn rate_limit_counts_forum_writes_and_audit_has_no_bodies() {
    let h = setup_with(
        "rate",
        Limits {
            write_per_min: 4,
            read_per_min: 1000,
        },
    );
    let d = room(&h).await; // 쓰기 2
    let p = format!("/relay/v1/forum/{d}/post");
    let (a, _) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-b","s":"x"}),
    )
    .await;
    let (b, _) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-c","s":"x"}),
    )
    .await;
    let (c, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-d","s":"x"}),
    )
    .await;
    assert_eq!(
        (a, b, c, code(&v)),
        (
            StatusCode::OK,
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS,
            "rate"
        )
    );
    // 토큰마다 따로
    let (st, _) = post(
        &h,
        &h.c_sub,
        &p,
        json!({"fr":"C-c-x","k":"q","s":"비밀 아닌 본문 글"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let rows = RelayDb::open(&h.db_path).unwrap().audit_rows().unwrap();
    assert!(rows
        .iter()
        .any(|r| r.2 == "forum_new" && r.3 && r.5.as_deref() == Some("D-20261129-01")));
    assert!(rows
        .iter()
        .any(|r| r.2 == "forum_post" && r.3 && r.5.as_deref() == Some("D-20261129-01 p001")));
    assert!(rows
        .iter()
        .any(|r| r.2 == "topic_new" && !r.3 && r.4 == "rate"));
    let dump = format!("{rows:?}");
    assert!(!dump.contains("비밀 아닌 본문") && !dump.contains("rly_"));
}

#[test]
fn forum_tables_are_append_only() {
    let dir = TempDir::new(format!("relay-forum-append-{}", std::process::id()));
    let p = dir.path().join("relay.db");
    drop(RelayDb::open(&p).unwrap());
    let c = rusqlite::Connection::open(&p).unwrap();
    c.execute_batch(
        "INSERT INTO topic(id, ts, ow, meta) VALUES ('T-a', 1, 'A-main', '{}');
         INSERT INTO topic_log(topic, lid, ts, fr, k, line) VALUES ('T-a', 'l001', 1, 'A-main', 'q', '{}');
         INSERT INTO room(id, ts, topic, mod, people, blind, rounds, meta) VALUES ('D-20261129-01', 1, 'T-a', 'A-main', 'A-main', '', 3, '{}');
         INSERT INTO room_post(room, pid, ts, fr, k, line) VALUES ('D-20261129-01', 'p001', 1, 'A-main', 'q', '{}');
         INSERT INTO fop(fr, cid, chash, res) VALUES ('A-main', 'c1234567', 'h', '{}');",
    )
    .unwrap();
    for sql in [
        "UPDATE topic SET ow = 'C-main'",
        "DELETE FROM topic",
        "UPDATE topic_log SET line = 'x'",
        "DELETE FROM topic_log",
        "UPDATE room SET mod = 'C-main'",
        "UPDATE room SET people = 'A-main,C-c-x'",
        "DELETE FROM room",
        "UPDATE room_post SET line = 'x'",
        "DELETE FROM room_post",
        "UPDATE fop SET res = 'x'",
        "DELETE FROM fop",
    ] {
        assert!(c.execute(sql, []).is_err(), "{sql}");
    }
}

#[tokio::test]
async fn review_m1_topic_owner_account_controls_rooms_summary_and_owner() {
    let h = setup("m1");
    let d = room(&h).await; // T-relay 담당 A-main
                            // 다른 계정 지휘는 남의 주제 아래 방을 못 연다(진행자 자리로 요약 권한을 얻지 못하게)
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/forum",
        json!({"fr":"C-main","q":"끼어들기","goal":"g","who":["C-main"],"topic":"T-relay"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_owner"));
    // 담당 계정의 다른 지휘는 연다(역할 안 이름은 자기 신고 — 계정 단위)
    let (st, v) = post(&h, &h.a_lead, "/relay/v1/forum", json!({"fr":"A-filings","q":"같은 계정","goal":"g","mod":"C-main","who":["A-main"],"topic":"T-relay"})).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let d2 = v["id"].as_str().unwrap().to_string();
    // 진행 중인 방의 진행자(C-main)는 주제 요약을 쓰되 담당은 못 바꾼다
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"진행자 판","ow":"C-main"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_owner"));
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"진행자 판"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    // 방을 결정하면 그 뒤 한 번은 쓸 수 있고(dec 뒤 새 판 — 15-7), 담당이 새 판을 쓴 뒤로는 못 쓴다
    post(
        &h,
        &h.c_lead,
        &format!("/relay/v1/forum/{d2}/dec"),
        json!({"fr":"C-main","s":"결론"}),
    )
    .await;
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"결정 반영 판"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, _) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-main","s":"담당 판"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"옛 진행자"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::FORBIDDEN, "not_owner"));
    // 담당은 그대로 A-main
    assert_eq!(
        RelayDb::open(&h.db_path)
            .unwrap()
            .topic_owner("T-relay")
            .unwrap()
            .as_deref(),
        Some("A-main")
    );
    // 다음 차례(nx)는 그 방 참가자만(검토 L3)
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":"x","nx":["C-c-outside"]}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::BAD_REQUEST, "bad_to"));
}

#[tokio::test]
async fn review_m2_caps_do_not_lock_topics_or_rooms_for_others() {
    let h = setup("m2");
    let d = room(&h).await;
    // 글이 상한까지 차도 진행자는 요약·결론으로 닫는다
    {
        let c = rusqlite::Connection::open(&h.db_path).unwrap();
        let tx = c.unchecked_transaction().unwrap();
        for i in 0..atom_relay::forum::MAX_ROOM_POSTS {
            tx.execute(
                "INSERT INTO room_post(room, pid, ts, fr, k, line) VALUES (?1, ?2, ?3, 'C-c-x', 'q', '{}')",
                rusqlite::params![d, format!("x{i}"), T0],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let (st, v) = post(
        &h,
        &h.c_sub,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-c-x","k":"q","s":"넘침"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::TOO_MANY_REQUESTS, "cap"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":"요약"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/dec"),
        json!({"fr":"A-main","s":"결론"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    // 재검토 요청 하루 상한은 계정·역할(토큰 칸)마다 — 하위 이름을 바꿔도 같은 칸, 담당·다른 계정은 그대로
    for i in 0..atom_relay::forum::MAX_ASKS_PER_DAY {
        let (st, v) = post(
            &h,
            &h.c_sub,
            "/relay/v1/topic/T-relay/ask",
            json!({"fr":format!("C-c-n{i}"),"k":"q","s":"질문"}),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{v}");
    }
    let (st, v) = post(
        &h,
        &h.c_sub,
        "/relay/v1/topic/T-relay/ask",
        json!({"fr":"C-c-other","k":"q","s":"질문"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::TOO_MANY_REQUESTS, "cap"));
    let (st, _) = post(
        &h,
        &h.a_sub,
        "/relay/v1/topic/T-relay/ask",
        json!({"fr":"A-c-y","k":"q","s":"질문"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/ask",
        json!({"fr":"C-main","k":"q","s":"질문"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-main","s":"판"}),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "재검토 요청이 차도 주제 요약은 된다: {v}"
    );
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"다음","goal":"g","who":["C-main"],"topic":"T-relay"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "재검토 요청이 차도 방은 열린다: {v}");
    // 새 주제·새 방 하루 상한은 계정별(한 계정이 남을 막지 못한다)
    for i in 1..atom_relay::forum::MAX_TOPICS_PER_ACCT_DAY {
        let (st, v) = post(
            &h,
            &h.a_lead,
            "/relay/v1/topic",
            json!({"fr":"A-main","id":format!("T-a{i}"),"s":"x"}),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{v}");
    }
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-filings","id":"T-over","s":"x"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::TOO_MANY_REQUESTS, "cap"));
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic",
        json!({"fr":"C-main","id":"T-cc","s":"x"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn review_m3_files_are_scoped() {
    let h = setup("m3");
    let d = room(&h).await;
    post(
        &h,
        &h.c_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-main","k":"q","s":"방 안 글"}),
    )
    .await;
    post(
        &h,
        &h.a_lead,
        &format!("/relay/v1/forum/{d}/sum"),
        json!({"fr":"A-main","s":"요약 본문","st":"converging"}),
    )
    .await;
    post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-main","s":"주제 요약 본문"}),
    )
    .await;
    post(
        &h,
        &h.a_lead,
        "/relay/v1/topic",
        json!({"fr":"A-main","id":"T-other","s":"다른 주제"}),
    )
    .await;
    // 목록: meta·상태 줄(sum·dec)만, 글·요약 본문 없음
    let l = files_q(&h, &h.c_sub, "").await;
    let posts = &l[&format!("forum/{d}/posts.jsonl")];
    assert!(posts.contains("\"k\":\"sum\"") && !posts.contains("방 안 글"));
    assert!(l.keys().all(|k| !k.ends_with(".md")), "{:?}", l.keys());
    assert!(l.contains_key("topic/T-other/meta.json"));
    // 방 하나: 그 방만, 글 전부 + 최신 요약
    let r = files_q(&h, &h.c_sub, &format!("?room={d}")).await;
    assert!(r[&format!("forum/{d}/posts.jsonl")].contains("방 안 글"));
    assert_eq!(r[&format!("forum/{d}/sum-1.md")], "요약 본문\n");
    assert!(r.keys().all(|k| !k.starts_with("topic/")));
    // 주제 하나: 그 주제만 + 그 주제 방들의 상태 줄
    let t = files_q(&h, &h.c_sub, "?topic=T-relay").await;
    assert_eq!(t["topic/T-relay/summary-1.md"], "주제 요약 본문\n");
    assert!(!t.contains_key("topic/T-other/meta.json"));
    assert!(!t[&format!("forum/{d}/posts.jsonl")].contains("방 안 글"));
    for q in [
        "?room=x",
        "?topic=relay",
        &format!("?room={d}&topic=T-relay"),
    ] {
        let (st, _) = call(
            &h,
            "GET",
            &format!("/relay/v1/forum/files{q}"),
            Some(&h.c_sub),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{q}");
    }
}

/// RELAY-AB3b-L ①·③: 다른 계정 진행자의 주제 요약은 계정별 몫(담당 몫을 쓰지 않음) · 한 이름이 방 글 상한을 혼자 채우지 못한다.
#[tokio::test]
async fn relay_low_topic_sum_quota_per_account_and_room_posts_per_name() {
    let h = setup("lowcaps");
    let d = room(&h).await;
    // ③ 이름 하나의 글 상한 — 그 이름만 막히고 다른 참가자는 그대로
    {
        let c = rusqlite::Connection::open(&h.db_path).unwrap();
        let tx = c.unchecked_transaction().unwrap();
        for i in 0..atom_relay::forum::MAX_ROOM_POSTS_PER_NAME {
            tx.execute(
                "INSERT INTO room_post(room, pid, ts, fr, k, line) VALUES (?1, ?2, ?3, 'C-c-x', 'q', '{}')",
                rusqlite::params![d, format!("x{i}"), T0],
            )
            .unwrap();
        }
        tx.commit().unwrap();
    }
    let (st, v) = post(
        &h,
        &h.c_sub,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-c-x","k":"q","s":"넘침"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::TOO_MANY_REQUESTS, "cap"));
    let (st, v) = post(
        &h,
        &h.c_lead,
        &format!("/relay/v1/forum/{d}/post"),
        json!({"fr":"C-main","k":"q","s":"다른 참가자는 쓴다"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    // ① 다른 계정(C) 진행자의 방 → 진행자 몫 20, 그 뒤에도 담당 계정(A)은 쓴다
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/forum",
        json!({"fr":"A-main","q":"진행자 몫","goal":"확인","mod":"C-main","who":["C-c-x"],"rounds":1,"topic":"T-relay"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    for _ in 0..atom_relay::forum::MAX_TOPIC_SUMS_MOD_PER_DAY {
        let (st, v) = post(
            &h,
            &h.c_lead,
            "/relay/v1/topic/T-relay/sum",
            json!({"fr":"C-main","s":"진행자 요약"}),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{v}");
    }
    let (st, v) = post(
        &h,
        &h.c_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"C-main","s":"넘침"}),
    )
    .await;
    assert_eq!((st, code(&v)), (StatusCode::TOO_MANY_REQUESTS, "cap"));
    let (st, v) = post(
        &h,
        &h.a_lead,
        "/relay/v1/topic/T-relay/sum",
        json!({"fr":"A-main","s":"담당 요약은 그대로"}),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
}
