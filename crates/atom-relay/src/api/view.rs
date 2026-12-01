//! 읽기 전용 보기(RELAY-VIEW) — `GET /relay/view`(정적 페이지)·`GET /relay/v1/view/*`(JSON).
//!
//! - 쓰기 경로 없음(GET만). 토큰은 `Authorization` 헤더로만, 역할은 **lead만**(그 밖은 403 — viewer 역할은 후속).
//! - 글·첨부는 인용 데이터다 — 서버는 아무것도 실행하지 않는다. 표시 글은 한 번 더 거른다(보이지 않는 글자 지움,
//!   비밀 모양이면 `[가림]`, 첨부는 `rules::mask_attachment`로 다시 가림). 가린 글을 되살리지 않는다.
//! - 페이지는 빌드 도구 없는 3파일(html·js·css)이고 인라인 스크립트가 없다 — CSP `default-src 'self'`.
//!   CORS 헤더는 내지 않는다(다른 출처가 읽지 못한다).

use super::{err, guard, lock, AppState, Op, WORK_PER_MIN};
use crate::db::{RelayDb, Tok};
use crate::forum::{Scope, View};
use crate::rules;
use crate::{RelayErr, Role};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const PAGE_HTML: &str = include_str!("../../../../tools/relay/view/index.html");
pub const PAGE_JS: &str = include_str!("../../../../tools/relay/view/app.js");
pub const PAGE_CSS: &str = include_str!("../../../../tools/relay/view/app.css");

const MASK: &str = "[가림]"; // i18n-ok
/// 늦음: 답 없이 이만큼(3시간 — 도구 `relay open`과 같은 규칙).
pub const STALE_MS: i64 = 3 * 3_600_000;
/// 감시가 조용하다고 보는 시간(40분 — 도구 `HB_WARN`과 같음).
pub const WATCH_QUIET_MS: i64 = 40 * 60_000;
pub const DEFAULT_LIMIT: usize = 200;
pub const MAX_LIMIT: usize = 500;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/relay/view", get(page_html))
        .route("/relay/view/app.js", get(page_js))
        .route("/relay/view/app.css", get(page_css))
        // 서버 모드에는 정적 자료 파일이 없다 — 같은 페이지가 읽는 자리에 "없음"을 돌려준다(404 소음 없이).
        .route("/relay/view/data.js", get(page_data))
        .route("/relay/v1/view/lines", get(view_lines))
        .route("/relay/v1/view/att/:id", get(view_att))
        .route("/relay/v1/view/forum", get(view_forum))
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; connect-src 'self'; \
base-uri 'none'; form-action 'none'; frame-ancestors 'none'; object-src 'none'";

fn asset(ct: &'static str, body: &'static str) -> Response {
    (
        [
            (header::CONTENT_TYPE, ct),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_FRAME_OPTIONS, "DENY"),
        ],
        body,
    )
        .into_response()
}
/// 서버에서는 `/relay/view`(끝 `/` 없음)로 열리므로 상대 경로가 `/relay/…`로 풀린다 — 절대 경로로 바꿔 내보낸다.
pub fn page_html_for_server() -> String {
    PAGE_HTML
        .replace("href=\"app.css\"", "href=\"/relay/view/app.css\"")
        .replace("src=\"data.js\"", "src=\"/relay/view/data.js\"")
        .replace("src=\"app.js\"", "src=\"/relay/view/app.js\"")
}
async fn page_html() -> Response {
    let body = page_html_for_server();
    (
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CONTENT_SECURITY_POLICY, CSP),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_FRAME_OPTIONS, "DENY"),
        ],
        body,
    )
        .into_response()
}
async fn page_js() -> Response {
    asset("text/javascript; charset=utf-8", PAGE_JS)
}
async fn page_css() -> Response {
    asset("text/css; charset=utf-8", PAGE_CSS)
}
async fn page_data() -> Response {
    asset("text/javascript; charset=utf-8", "window.RELAY_DATA = null;\n")
}

// ---------- 글 거르기 ----------

fn hidden_char(c: char) -> bool {
    rules::is_spoof_char(c)
        || matches!(c as u32,
            0x00ad | 0x034f | 0x115f | 0x1160 | 0x180e | 0x2800 | 0x3164 | 0xffa0 | 0x2060..=0x2064 | 0xfe00..=0xfe0f | 0xe0000..=0xe007f)
}

/// 보이지 않는 글자를 지운다(표시를 속이는 글자 — 줄바꿈·탭은 둔다).
pub fn strip_hidden(s: &str) -> String {
    s.chars().filter(|c| !hidden_char(*c)).collect()
}

/// 표시 글: 숨은 글자 지움 + 비밀 모양이면 통째로 `[가림]`.
fn clean(s: &str) -> String {
    let c = strip_hidden(s);
    if rules::secret_reason(&c).is_some() {
        MASK.to_string()
    } else {
        c
    }
}

fn view_headers() -> [(header::HeaderName, HeaderValue); 3] {
    [
        (header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff")),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'none'; frame-ancestors 'none'"),
        ),
    ]
}

fn json_ok(v: Value) -> Response {
    (StatusCode::OK, view_headers(), Json(v)).into_response()
}

/// lead 토큰만(그 밖은 403). 읽기 제한 + 무거운 읽기 제한(`/work`와 같은 상한 — 줄 5천 개를 훑는다).
fn lead_guard<'a>(
    s: &'a AppState,
    h: &HeaderMap,
    now: i64,
    act: &str,
    heavy: bool,
) -> Result<(std::sync::MutexGuard<'a, super::Inner>, Tok), RelayErr> {
    let mut g = lock(s)?;
    let tok = guard(&mut g, h, now, s.limits, Op::Read, act)?;
    if tok.role != Role::Lead {
        return Err(RelayErr::new(403, "forbidden", "보기는 지휘 토큰만 쓴다"));
    }
    if heavy {
        let minute = now.div_euclid(60_000);
        let e = g.heavy.entry(format!("v{}", tok.short)).or_insert((minute, 0));
        if e.0 != minute {
            *e = (minute, 0);
        }
        e.1 += 1;
        if e.1 > WORK_PER_MIN {
            return Err(RelayErr::new(429, "rate", "보기 조회 분당 제한을 넘었다 — 잠시 뒤 다시"));
        }
    }
    Ok((g, tok))
}

// ---------- 줄 목록 ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinesQ {
    from: Option<String>,
    to: Option<String>,
    /// 이름(보낸이나 받는이 — 정확히 같은 이름)
    who: Option<String>,
    /// 주제
    t: Option<String>,
    /// 종류
    k: Option<String>,
    /// 답 없는 요청만(`1`)
    open: Option<u8>,
    /// 요약 글자 찾기
    q: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
}

fn bad_q() -> RelayErr {
    RelayErr::new(400, "bad_query", "질의 인자가 맞지 않다")
}

/// 줄 하나를 보기 꼴로 거른다(모르는 칸은 싣지 않는다).
fn view_line(v: &Value) -> Option<Value> {
    let o = v.as_object()?;
    let st = |k: &str| o.get(k).and_then(Value::as_str).map(clean);
    let arr = |k: &str| -> Vec<String> {
        o.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(clean).collect())
            .unwrap_or_default()
    };
    let refs = arr("ref");
    let att = refs
        .iter()
        .find_map(|r| r.strip_prefix("att:"))
        .filter(|a| rules::id_ok(a))
        .map(str::to_string);
    Some(json!({
        "id": st("id")?, "ts": o.get("ts")?.as_i64()?, "fr": st("fr")?, "to": arr("to"),
        "k": st("k")?, "t": st("t").unwrap_or_default(), "re": st("re"), "s": st("s").unwrap_or_default(),
        "ref": refs, "due": st("due"), "u": o.get("u").and_then(Value::as_u64).unwrap_or(0),
        "qt": o.get("qt").and_then(Value::as_u64).unwrap_or(0), "att": att,
    }))
}

fn kst_today(now: i64) -> String {
    crate::db::kst_date(now)
}

/// 상태: 요청(req·ask)을 `re`로 가리키는 마지막 답 종류 — 없으면 open.
fn annotate(lines: &mut [Value], now: i64) {
    let mut last: HashMap<String, String> = HashMap::new();
    for l in lines.iter() {
        let (Some(re), Some(k)) = (l["re"].as_str(), l["k"].as_str()) else {
            continue;
        };
        if rules::ANSWER_KINDS.contains(&k) {
            last.insert(re.to_string(), k.to_string());
        }
    }
    let today = kst_today(now);
    for l in lines.iter_mut() {
        let k = l["k"].as_str().unwrap_or("").to_string();
        if k != "req" && k != "ask" {
            continue;
        }
        let id = l["id"].as_str().unwrap_or("").to_string();
        let st = last.get(&id).cloned();
        let open = st.is_none();
        let ts = l["ts"].as_i64().unwrap_or(0);
        let due_past = l["due"].as_str().is_some_and(|d| d < today.as_str());
        l["st"] = json!(st.unwrap_or_else(|| "open".to_string()));
        l["late"] = json!(open && (due_past || now - ts > STALE_MS));
    }
}

fn norm(s: &Option<String>) -> Option<&str> {
    s.as_deref().map(str::trim).filter(|x| !x.is_empty())
}

async fn view_lines(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<LinesQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Response, RelayErr> {
        let (g, _) = lead_guard(&s, &h, now, "view_lines", true)?;
        let Query(q) = q.map_err(|_| bad_q())?;
        if let Some(k) = norm(&q.k) {
            if !rules::KINDS.contains(&k) {
                return Err(bad_q());
            }
        }
        let limit = q.limit.unwrap_or(DEFAULT_LIMIT);
        if limit == 0 || limit > MAX_LIMIT {
            return Err(bad_q());
        }
        let offset = q.offset.unwrap_or(0);
        let raw = g.db.lines(norm(&q.from), norm(&q.to))?;
        let mut all: Vec<Value> = raw
            .iter()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter_map(|v| view_line(&v))
            .collect();
        annotate(&mut all, now);
        let who = norm(&q.who).map(strip_hidden);
        let t = norm(&q.t).map(strip_hidden);
        let k = norm(&q.k);
        let needle = norm(&q.q).map(|x| strip_hidden(x).to_lowercase());
        let open_only = q.open == Some(1);
        let mut hit: Vec<&Value> = all
            .iter()
            .filter(|l| {
                who.as_deref().is_none_or(|w| {
                    l["fr"].as_str() == Some(w)
                        || l["to"].as_array().is_some_and(|a| a.iter().any(|x| x.as_str() == Some(w)))
                }) && t.as_deref().is_none_or(|t| l["t"].as_str() == Some(t))
                    && k.is_none_or(|k| l["k"].as_str() == Some(k))
                    && (!open_only || l["st"].as_str() == Some("open"))
                    && needle
                        .as_deref()
                        .is_none_or(|n| l["s"].as_str().is_some_and(|s| s.to_lowercase().contains(n)))
            })
            .collect();
        // 새것이 먼저(쪽 나눔은 새것부터)
        hit.reverse();
        let total = hit.len();
        let page: Vec<Value> = hit.into_iter().skip(offset).take(limit).cloned().collect();
        let more = offset + page.len() < total;
        let hb: Vec<Value> = g
            .db
            .watch_seen()?
            .into_iter()
            .map(|(fr, ts)| json!({ "fr": clean(&fr), "ts": ts, "quiet": now - ts > WATCH_QUIET_MS }))
            .collect();
        Ok(json_ok(json!({
            "now": now, "total": total, "offset": offset, "more": more,
            "lines": page, "hb": hb, "qt": 1,
        })))
    };
    run().unwrap_or_else(err)
}

// ---------- 첨부 ----------

async fn view_att(State(s): State<AppState>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Response, RelayErr> {
        let (g, _) = lead_guard(&s, &h, now, "view_att", false)?;
        if !rules::id_ok(&id) {
            return Err(RelayErr::new(400, "bad_id", "id 형식이 아니다"));
        }
        let b = g
            .db
            .get_att(&id)?
            .ok_or_else(|| RelayErr::new(404, "not_found", "첨부가 없다"))?;
        // 저장 때 가렸지만 한 번 더(보기는 두 번째 겹) — 숨은 글자를 지우고 비밀 모양 줄은 [가림]
        let (body, masked, _) = rules::mask_attachment(&strip_hidden(&b));
        Ok(json_ok(json!({ "id": id, "qt": 1, "masked": masked, "body": body })))
    };
    run().unwrap_or_else(err)
}

// ---------- 토론방·주제 ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ForumQ {
    room: Option<String>,
    topic: Option<String>,
}

async fn view_forum(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<ForumQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Response, RelayErr> {
        let (g, tok) = lead_guard(&s, &h, now, "view_forum", true)?;
        let Query(q) = q.map_err(|_| bad_q())?;
        let scope = match (&q.room, &q.topic) {
            (None, None) => Scope::List,
            (Some(d), None) if crate::forum::room_ok(d) => Scope::Room(d),
            (None, Some(t)) if crate::forum::topic_ok(t) => Scope::Topic(t),
            _ => return Err(bad_q()),
        };
        let files = forum_view(&g.db, &tok, scope)?;
        Ok(json_ok(json!({ "qt": 1, "files": files })))
    };
    run().unwrap_or_else(err)
}

/// 읽는 토큰 몫의 `forum_files`(가림 대상 결론은 그 토큰이 볼 수 있을 때만 — 숨은 글자 지움).
fn forum_view(db: &RelayDb, tok: &Tok, scope: Scope<'_>) -> Result<Vec<Value>, RelayErr> {
    Ok(db
        .forum_files(View::Agent(tok, scope))?
        .into_iter()
        .map(|(p, b)| json!({ "p": clean(&p), "b": rules::mask_attachment(&strip_hidden(&b)).0 }))
        .collect())
}
