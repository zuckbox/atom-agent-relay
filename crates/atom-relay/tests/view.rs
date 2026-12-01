//! 읽기 전용 보기(RELAY-VIEW) 시험 — 권한(lead만·쓰기 없음·토큰 없음 401)·필터·쪽 나눔·늦음·가림 유지·숨은 글자·정적 페이지 헤더.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use atom_relay::{router, AppState, Limits, RelayDb, Role};
use relay_testutil::TempDir;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const T0: i64 = 1_795_921_200_000; // 2026-11-29 12:00 KST

struct H {
    _dir: TempDir,
    db_path: std::path::PathBuf,
    app: axum::Router,
    lead: String,
    clead: String,
    sub: String,
    srv: String,
}

fn setup(name: &str) -> H {
    let dir = TempDir::new(format!("relay-view-{name}-{}", std::process::id()));
    let db_path = dir.path().join("relay.db");
    let db = RelayDb::open(&db_path).unwrap();
    for (n, r) in [("A-main", Role::Lead), ("C-main", Role::Lead), ("S-server", Role::Server)] {
        db.roster_add(n, r, T0).unwrap();
    }
    let lead = db.token_new('A', Role::Lead, "lead", T0).unwrap().0;
    let clead = db.token_new('C', Role::Lead, "clead", T0).unwrap().0;
    let sub = db.token_new('A', Role::Sub, "sub", T0).unwrap().0;
    let srv = db.token_new('S', Role::Server, "srv", T0).unwrap().0;
    let app = router(AppState::new(
        db,
        Arc::new(|| T0 + 5 * 3_600_000), // 보는 시각 = 글 5시간 뒤(늦음 판정용)
        Limits { write_per_min: 1000, read_per_min: 1000 },
    ));
    H { _dir: dir, db_path, app, lead, clead, sub, srv }
}

async fn call(h: &H, method: &str, uri: &str, tok: Option<&str>, body: Option<Value>) -> (StatusCode, HeaderMap, String) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = tok {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(v) => b.header("content-type", "application/json").body(Body::from(v.to_string())).unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = h.app.clone().oneshot(req).await.unwrap();
    let (st, hd) = (res.status(), res.headers().clone());
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (st, hd, String::from_utf8(bytes.to_vec()).unwrap())
}
async fn get_json(h: &H, uri: &str, tok: &str) -> (StatusCode, Value) {
    let (st, _, b) = call(h, "GET", uri, Some(tok), None).await;
    (st, serde_json::from_str(&b).unwrap_or(Value::Null))
}
async fn send(h: &H, v: Value) -> Value {
    let tok = if v["fr"] == "C-main" { &h.clead } else { &h.lead };
    let (st, _, b) = call(h, "POST", "/relay/v1/msg", Some(tok), Some(v)).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    serde_json::from_str(&b).unwrap()
}

async fn seed(h: &H) {
    send(h, json!({"fr":"A-main","to":["C-main"],"k":"req","t":"E1","s":"첫 요청 alpha"})).await;
    send(h, json!({"fr":"A-main","to":["C-main"],"k":"req","t":"E2","s":"둘째 요청 beta","due":"2026-11-28"})).await;
    send(h, json!({"fr":"C-main","to":["A-main"],"k":"done","t":"E1","re":"A-main-20261129-0001","s":"끝냈다"})).await;
    send(h, json!({"fr":"A-main","to":["C-main"],"k":"note","t":"E3","s":"참고 gamma"})).await;
}

#[tokio::test]
async fn permissions_read_only_and_no_cors() {
    let h = setup("perm");
    seed(&h).await;
    for uri in ["/relay/v1/view/lines", "/relay/v1/view/att/A-main-20261129-0001", "/relay/v1/view/forum"] {
        let (st, _, _) = call(&h, "GET", uri, None, None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{uri} 토큰 없음");
        let (st, _, _) = call(&h, "GET", uri, Some("rly_nope"), None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{uri} 가짜 토큰");
        let (st, _, b) = call(&h, "GET", uri, Some(&h.sub), None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{uri} 하위 {b}");
        let (st, _, _) = call(&h, "GET", uri, Some(&h.srv), None).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{uri} 서버 토큰");
    }
    // 쓰기 거부: 보기 경로에 GET 말고는 길이 없다
    for m in ["POST", "PUT", "DELETE", "PATCH"] {
        for uri in ["/relay/v1/view/lines", "/relay/v1/view/att/x", "/relay/v1/view/forum", "/relay/view"] {
            let (st, _, _) = call(&h, m, uri, Some(&h.lead), Some(json!({}))).await;
            assert_eq!(st, StatusCode::METHOD_NOT_ALLOWED, "{m} {uri}");
        }
    }
    let (st, hd, _) = call(&h, "GET", "/relay/v1/view/lines", Some(&h.lead), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(hd.get("access-control-allow-origin").is_none(), "CORS는 닫는다");
    assert_eq!(hd.get("x-content-type-options").unwrap(), "nosniff");
    // 사전 요청(OPTIONS)에도 CORS 허용 없음
    let (_, hd, _) = call(&h, "OPTIONS", "/relay/v1/view/lines", None, None).await;
    assert!(hd.get("access-control-allow-origin").is_none());
}

#[tokio::test]
async fn filters_state_late_and_paging() {
    let h = setup("filters");
    seed(&h).await;
    let (st, v) = get_json(&h, "/relay/v1/view/lines", &h.lead).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["total"], 4);
    // 새것이 먼저
    assert_eq!(v["lines"][0]["id"], "A-main-20261129-0003");
    let by_id = |id: &str| v["lines"].as_array().unwrap().iter().find(|l| l["id"] == id).unwrap().clone();
    let r1 = by_id("A-main-20261129-0001");
    assert_eq!((r1["st"].as_str(), r1["late"].as_bool()), (Some("done"), Some(false)), "답 있으면 늦음 아님");
    let r2 = by_id("A-main-20261129-0002");
    assert_eq!((r2["st"].as_str(), r2["late"].as_bool()), (Some("open"), Some(true)), "답 없고 5시간·기한 지남");
    assert!(by_id("A-main-20261129-0003").get("st").is_none(), "note는 상태 없음");
    // 필터
    let n = |q: &str| {
        let q = q.to_string();
        let h = &h;
        async move { get_json(h, &format!("/relay/v1/view/lines?{q}"), &h.lead).await.1["total"].as_u64().unwrap() }
    };
    assert_eq!(n("who=C-main").await, 4); // 보낸이거나 받는이
    assert_eq!(n("who=Z-none").await, 0);
    assert_eq!(n("t=E1").await, 2);
    assert_eq!(n("k=req").await, 2);
    assert_eq!(n("open=1").await, 1);
    assert_eq!(n("q=BETA").await, 1); // 대소문자 무시
    assert_eq!(n("from=2026-11-30").await, 0);
    assert_eq!(n("from=2026-11-29&to=2026-11-29").await, 4);
    // 쪽 나눔
    let (_, p1) = get_json(&h, "/relay/v1/view/lines?limit=3", &h.lead).await;
    assert_eq!((p1["lines"].as_array().unwrap().len(), p1["more"].as_bool()), (3, Some(true)));
    let (_, p2) = get_json(&h, "/relay/v1/view/lines?limit=3&offset=3", &h.lead).await;
    assert_eq!((p2["lines"].as_array().unwrap().len(), p2["more"].as_bool()), (1, Some(false)));
    // 나쁜 질의
    for q in ["k=bogus", "limit=0", "limit=501", "nope=1", "from=2026-13-40", "open=x"] {
        let (st, _) = get_json(&h, &format!("/relay/v1/view/lines?{q}"), &h.lead).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{q}");
    }
}

#[tokio::test]
async fn watch_flags_quiet() {
    let h = setup("hb");
    // 감시 시각: A-main은 방금(보는 시각 − 1분), C-main은 2시간 전
    {
        let c = rusqlite::Connection::open(&h.db_path).unwrap();
        let now = T0 + 5 * 3_600_000;
        c.execute("INSERT INTO watch_seen(name, ts) VALUES ('A-main', ?1), ('C-main', ?2)", [now - 60_000, now - 7_200_000]).unwrap();
    }
    let (_, v) = get_json(&h, "/relay/v1/view/lines", &h.lead).await;
    let hb = v["hb"].as_array().unwrap();
    let q = |n: &str| hb.iter().find(|x| x["fr"] == n).unwrap()["quiet"].as_bool().unwrap();
    assert!(!q("A-main"));
    assert!(q("C-main"));
}

#[tokio::test]
async fn mask_kept_hidden_chars_stripped_and_att_quoted() {
    let h = setup("mask");
    // 서버 쓰기는 비밀 모양 줄을 거부한다
    let (st, _, _) = call(
        &h,
        "POST",
        "/relay/v1/msg",
        Some(&h.lead),
        Some(json!({"fr":"A-main","to":["C-main"],"k":"note","t":"E1","s":"토큰 ghp_ABCDEFGHIJKLMNOPQRSTUV"})),
    )
    .await;
    assert_ne!(st, StatusCode::OK);
    // 첨부는 저장 때 가려진다 → 보기에서도 [가림] 그대로
    let p = send(&h, json!({"fr":"A-main","to":["C-main"],"k":"note","t":"E1","s":"첨부","att":"정상 줄\npassword: hunter2hunter2\n끝"})).await;
    let id = p["id"].as_str().unwrap();
    let (st, v) = get_json(&h, &format!("/relay/v1/view/att/{id}"), &h.lead).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let body = v["body"].as_str().unwrap();
    assert!(body.contains("[가림]") && !body.contains("hunter2"), "{body}");
    assert_eq!(v["qt"], 1, "인용 데이터 표시");
    // DB에 직접 박힌(쓰기 검사를 거치지 않은) 나쁜 줄도 보기가 한 번 더 거른다
    {
        let c = rusqlite::Connection::open(&h.db_path).unwrap();
        let line = json!({"id":"A-main-20261129-0900","ts":T0,"fr":"A-main","to":["C-main"],"k":"note","t":"E9",
            "s":"가\u{202e}림\u{200b}표\u{feff}시\u{3164}\u{2800}\u{115f}\u{1160}\u{ffa0}"})
        .to_string();
        let sec = json!({"id":"A-main-20261129-0901","ts":T0+1,"fr":"A-main","to":["C-main"],"k":"note","t":"E9",
            "s":"key ghp_ABCDEFGHIJKLMNOPQRSTUV"})
        .to_string();
        for (id, ts, l) in [("A-main-20261129-0900", T0, line), ("A-main-20261129-0901", T0 + 1, sec)] {
            c.execute(
                "INSERT INTO msg(id, ts, fr, to_list, k, t, re, cid, chash, line) VALUES (?1, ?2, 'A-main', '[\"C-main\"]', 'note', 'E9', NULL, NULL, NULL, ?3)",
                rusqlite::params![id, ts, l],
            )
            .unwrap();
        }
        c.execute(
            "INSERT INTO att(id, body, masked) VALUES ('A-main-20261129-0902', ?1, 0)",
            [format!("숨{}김\n-----BEGIN {k}-----\nabc\n-----END {k}-----\n", '\u{202e}', k = ["PRIVATE", "KEY"].join(" "))],
        )
        .unwrap();
    }
    let (_, v) = get_json(&h, "/relay/v1/view/lines?t=E9", &h.lead).await;
    let ls = v["lines"].as_array().unwrap();
    let find = |id: &str| ls.iter().find(|l| l["id"] == id).unwrap()["s"].as_str().unwrap().to_string();
    assert_eq!(find("A-main-20261129-0900"), "가림표시");
    assert_eq!(find("A-main-20261129-0901"), "[가림]");
    let (_, a) = get_json(&h, "/relay/v1/view/att/A-main-20261129-0902", &h.lead).await;
    let body = a["body"].as_str().unwrap();
    assert!(body.starts_with("숨김\n") && !body.contains("abc") && !body.contains('\u{202e}'), "{body}");
    // 없는 첨부·나쁜 id
    let (st, _) = get_json(&h, "/relay/v1/view/att/A-main-20261129-7777", &h.lead).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (st, _) = get_json(&h, "/relay/v1/view/att/..%2Fetc", &h.lead).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn forum_list_and_static_page_headers() {
    let h = setup("forum");
    let (st, _, b) = call(&h, "POST", "/relay/v1/topic", Some(&h.lead), Some(json!({"fr":"A-main","id":"T-x","s":"주제 설명"}))).await;
    assert_eq!(st, StatusCode::OK, "{b}");
    let (st, _, b) = call(
        &h,
        "POST",
        "/relay/v1/forum",
        Some(&h.lead),
        Some(json!({"fr":"A-main","q":"무엇을?","goal":"정한다","who":["C-main"],"topic":"T-x"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{b}");
    let (st, v) = get_json(&h, "/relay/v1/view/forum", &h.lead).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let ps: Vec<&str> = v["files"].as_array().unwrap().iter().map(|f| f["p"].as_str().unwrap()).collect();
    assert!(ps.contains(&"forum/D-20261129-01/meta.json") && ps.contains(&"topic/T-x/meta.json"), "{ps:?}");
    let (st, _) = get_json(&h, "/relay/v1/view/forum?room=D-20261129-01", &h.lead).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = get_json(&h, "/relay/v1/view/forum?room=../x", &h.lead).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    // 정적 페이지: 토큰 없이 열리고, CSP는 엄격하며, 인라인 스크립트·인라인 이벤트 속성이 없다
    for (uri, ct) in [
        ("/relay/view", "text/html"),
        ("/relay/view/app.js", "text/javascript"),
        ("/relay/view/app.css", "text/css"),
        ("/relay/view/data.js", "text/javascript"),
    ] {
        let (st, hd, body) = call(&h, "GET", uri, None, None).await;
        assert_eq!(st, StatusCode::OK, "{uri}");
        assert!(hd["content-type"].to_str().unwrap().starts_with(ct));
        let csp = hd["content-security-policy"].to_str().unwrap();
        assert!(csp.contains("default-src 'self'") && csp.contains("frame-ancestors 'none'") && !csp.contains("unsafe-inline"), "{csp}");
        assert_eq!(hd["x-content-type-options"], "nosniff");
        assert!(hd.get("access-control-allow-origin").is_none());
        if uri == "/relay/view" {
            for tag in body.split("<script").skip(1) {
                assert!(tag.trim_start().starts_with("src="), "인라인 스크립트 금지: {tag:.40}");
            }
            assert!(body.contains("src=\"/relay/view/app.js\"") && body.contains("href=\"/relay/view/app.css\""), "절대 경로");
            let lower = body.to_lowercase();
            assert!(!lower.contains(" onclick") && !lower.contains(" onerror") && !lower.contains("javascript:"));
        }
        if uri == "/relay/view/app.js" {
            assert!(!body.contains("innerHTML") && !body.contains("outerHTML") && !body.contains("insertAdjacentHTML") && !body.contains("document.write") && !body.contains("eval(") && !body.contains("localStorage") && !body.contains("sessionStorage"));
            assert!(!body.contains("location.search") && !body.contains("location.hash"), "토큰을 주소에서 받지 않는다");
        }
    }
}
