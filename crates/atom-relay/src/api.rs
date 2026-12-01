//! `/relay/v1` 라우터(docs/concepts.md). 모든 경로가 토큰을 요구한다(`Authorization: Bearer rly_…`).
//!
//! - 서버는 글·첨부로 아무것도 실행하지 않는다(3절 규칙 3, 18-8 S4) — 저장·조회만.
//! - 쓰기는 모두 감사 한 줄(성공·거부), 인증 실패도 감사(토큰 값은 남기지 않는다).
//! - 토큰별 분당 제한(쓰기·읽기 따로 — 18-8 S9). 요청 본문 상한.
//! - 요청의 모르는 칸·모르는 질의 인자는 거부(`deny_unknown_fields`).

mod view;
use crate::db::{NewMsg, RelayDb, RelayErr, Tok};
use crate::forum::{
    FDone, RoomDec, RoomNew, RoomPost, RoomSum, Scope, TopicAsk, TopicNew, TopicSum, View,
};
use axum::extract::rejection::{JsonRejection, QueryRejection};
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// 시계(밀리초) — 시험이 바꿀 수 있게.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// 분당 제한.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub write_per_min: u32,
    pub read_per_min: u32,
}
impl Default for Limits {
    fn default() -> Self {
        Limits {
            write_per_min: 30,
            read_per_min: 600,
        }
    }
}

struct Inner {
    db: RelayDb,
    /// 토큰(해시 앞 12자) → (분, 쓰기 수, 읽기 수)
    rate: HashMap<String, (i64, u32, u32)>,
    /// 인증 실패 (분, 수) — 감사는 분당 앞 20건 + 넘친 사실 한 줄만(감사 표가 끝없이 크지 않게 — 검토 M4)
    unauth: (i64, u32),
    /// 지금 기다리는 장기 폴링(토큰 → 수) — 연결을 붙들어 자원을 쓰지 못하게 상한(AB3a-3).
    waiting: HashMap<String, u32>,
    /// 무거운 읽기(`/work` — 줄 글자 훑기) 토큰별 (분, 수). 읽기 분당 제한과 따로 더 좁게(검토 L1).
    heavy: HashMap<String, (i64, u32)>,
}

#[derive(Clone)]
pub struct AppState {
    inner: Arc<Mutex<Inner>>,
    clock: Clock,
    limits: Limits,
    /// 새 줄 알림(가장 큰 `msg.seq`) — 장기 폴링이 기다린다. 잠금 밖에서 기다린다.
    tick: Arc<tokio::sync::watch::Sender<i64>>,
    /// 서버를 멈추는 중 — 기다리는 장기 폴링을 바로 돌려보낸다(정상 종료가 50초씩 밀리지 않게).
    closing: Arc<tokio::sync::watch::Sender<bool>>,
}

impl AppState {
    pub fn new(db: RelayDb, clock: Clock, limits: Limits) -> Self {
        let top = db.max_seq().unwrap_or(0);
        AppState {
            inner: Arc::new(Mutex::new(Inner {
                db,
                rate: HashMap::new(),
                unauth: (0, 0),
                waiting: HashMap::new(),
                heavy: HashMap::new(),
            })),
            clock,
            limits,
            tick: Arc::new(tokio::sync::watch::channel(top).0),
            closing: Arc::new(tokio::sync::watch::channel(false).0),
        }
    }

    /// 멈추기 시작: 기다리는 장기 폴링을 "없음"으로 바로 끝내고, 새 장기 폴링도 기다리지 않는다.
    pub fn close(&self) {
        self.closing.send_replace(true);
    }
}

/// 인증 실패 감사는 분당 이만큼(넘으면 "넘침" 한 줄, 그 뒤 그 분 동안 감사 없음).
pub const UNAUTH_AUDIT_PER_MIN: u32 = 20;
/// 인증 실패가 분당 이만큼을 넘으면 그 분 동안 토큰 없는 요청은 바로 429.
pub const UNAUTH_PER_MIN: u32 = 300;

/// 장기 폴링 한 번의 최대 대기(초) — 프록시가 빈 연결을 끊기 전에 돌려준다.
pub const WAIT_MAX_S: u64 = 50;
/// 장기 폴링 기본 대기(초).
pub const WAIT_DEFAULT_S: u64 = 25;
/// 토큰 하나가 동시에 붙들 수 있는 장기 폴링 수(한 계정의 하위가 하위 토큰 하나를 함께 쓴다 — 검토 L).
pub const WAIT_PER_TOKEN: u32 = 16;
/// 서버 전체 동시 장기 폴링 수(대기 하나는 값이 싸다 — 토큰 몇 개가 다 차지하지 못하게, 재검토 L-2).
pub const WAIT_TOTAL: u32 = 512;
/// `/work`(작업 ID 줄 — 줄 글자를 훑는다) 토큰별 분당 상한(검토 L1).
pub const WORK_PER_MIN: u32 = 30;

/// 요청 본문 상한(첨부 64KB + JSON 이스케이프 여유).
pub const BODY_LIMIT: usize = 256 * 1024;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/relay/v1/msg", post(post_msg))
        .route("/relay/v1/msg/:id", get(get_msg))
        .route("/relay/v1/att/:id", get(get_att))
        .route("/relay/v1/inbox", get(get_inbox))
        .route("/relay/v1/thread/:t", get(get_thread))
        .route("/relay/v1/lines", get(get_lines))
        .route("/relay/v1/whoami", get(get_whoami))
        .route("/relay/v1/wait", get(get_wait))
        .route("/relay/v1/hb", get(get_hb))
        .route("/relay/v1/work/:w", get(get_work))
        .route("/relay/v1/topic", post(post_topic_new))
        .route("/relay/v1/topic/:t/sum", post(post_topic_sum))
        .route("/relay/v1/topic/:t/ask", post(post_topic_ask))
        .route("/relay/v1/forum", post(post_room_new))
        .route("/relay/v1/forum/files", get(get_forum_files))
        .route("/relay/v1/forum/:d/post", post(post_room_post))
        .route("/relay/v1/forum/:d/sum", post(post_room_sum))
        .route("/relay/v1/forum/:d/dec", post(post_room_dec))
        .merge(view::routes())
        .fallback(|| async { err(RelayErr::new(404, "no_route", "없는 경로")) })
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(state)
}

fn err(e: RelayErr) -> Response {
    let st = StatusCode::from_u16(e.status).unwrap_or(StatusCode::BAD_REQUEST);
    (
        st,
        Json(serde_json::json!({ "error": e.msg, "code": e.code })),
    )
        .into_response()
}

fn ndjson(lines: Vec<String>) -> Response {
    let mut body = String::new();
    for l in lines {
        body.push_str(&l);
        body.push('\n');
    }
    (
        [(header::CONTENT_TYPE, "application/x-ndjson; charset=utf-8")],
        body,
    )
        .into_response()
}

fn bearer(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Read,
    Write,
}

/// 인증 + 분당 제한. 실패는 감사(토큰 값 없이).
fn guard(
    inner: &mut Inner,
    h: &HeaderMap,
    now: i64,
    limits: Limits,
    op: Op,
    act: &str,
) -> Result<Tok, RelayErr> {
    let minute = now.div_euclid(60_000);
    if inner.unauth.0 != minute {
        inner.unauth = (minute, 0);
    }
    if inner.unauth.1 > UNAUTH_PER_MIN && bearer(h).is_none() {
        // 토큰 없는 요청 홍수: 그 분 동안 감사·DB 조회 없이 거절
        return Err(RelayErr::new(
            429,
            "rate",
            "인증 실패가 너무 많다 — 잠시 뒤 다시",
        ));
    }
    let tok = match bearer(h) {
        Some(t) => inner.db.auth(t)?,
        None => None,
    };
    let Some(tok) = tok else {
        inner.unauth.1 = inner.unauth.1.saturating_add(1);
        let n = inner.unauth.1;
        if n <= UNAUTH_AUDIT_PER_MIN {
            inner
                .db
                .audit(now, "-", "-", act, false, "unauthorized", None)?;
        } else if n == UNAUTH_AUDIT_PER_MIN + 1 {
            inner
                .db
                .audit(now, "-", "-", "auth", false, "unauthorized_flood", None)?;
        }
        return Err(RelayErr::new(
            401,
            "unauthorized",
            "토큰이 없거나 맞지 않다(폐기된 토큰 포함)",
        ));
    };
    let e = inner
        .rate
        .entry(tok.short.clone())
        .or_insert((minute, 0, 0));
    if e.0 != minute {
        *e = (minute, 0, 0);
    }
    let over = match op {
        Op::Write => {
            e.1 += 1;
            e.1 > limits.write_per_min
        }
        Op::Read => {
            e.2 += 1;
            e.2 > limits.read_per_min
        }
    };
    if over {
        if op == Op::Write {
            inner.db.audit(
                now,
                &tok.acct.to_string(),
                tok.role.as_str(),
                act,
                false,
                "rate",
                None,
            )?;
        }
        return Err(RelayErr::new(
            429,
            "rate",
            "분당 제한을 넘었다 — 잠시 뒤 다시",
        ));
    }
    Ok(tok)
}

fn lock(s: &AppState) -> Result<std::sync::MutexGuard<'_, Inner>, RelayErr> {
    s.inner
        .lock()
        .map_err(|_| RelayErr::new(500, "lock", "저장소 잠금 오류"))
}

async fn post_msg(
    State(s): State<AppState>,
    h: HeaderMap,
    body: Result<Json<NewMsg>, JsonRejection>,
) -> Response {
    let now = (s.clock)();
    let mut g = match lock(&s) {
        Ok(g) => g,
        Err(e) => return err(e),
    };
    let tok = match guard(&mut g, &h, now, s.limits, Op::Write, "msg") {
        Ok(t) => t,
        Err(e) => return err(e),
    };
    let (acct, role) = (tok.acct.to_string(), tok.role.as_str());
    let m = match body {
        Ok(Json(m)) => m,
        Err(_) => {
            let _ = g.db.audit(now, &acct, role, "msg", false, "bad_body", None);
            return err(RelayErr::new(
                400,
                "bad_body",
                "본문이 형식에 맞지 않다(모르는 칸·빠진 칸·JSON 오류 — 값은 찍지 않음)",
            ));
        }
    };
    match g.db.post(&tok, &m, now) {
        Ok(p) => {
            let code = if p.dup { "dup" } else { "ok" };
            if let Err(e) = g.db.audit(now, &acct, role, "msg", true, code, Some(&p.id)) {
                return err(e);
            }
            if !p.dup {
                // 장기 폴링을 깨운다(잠금 안에서 값만 바꿈 — 기다리는 쪽은 잠금 밖)
                if let Ok(top) = g.db.max_seq() {
                    s.tick.send_replace(top);
                }
            }
            (StatusCode::OK, Json(p)).into_response()
        }
        Err(e) => {
            let _ = g.db.audit(now, &acct, role, "msg", false, e.code, None);
            err(e)
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxQ {
    me: String,
    #[serde(default)]
    days: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinesQ {
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MeQ {
    me: String,
}

fn bad_query() -> RelayErr {
    RelayErr::new(
        400,
        "bad_query",
        "질의 인자가 형식에 맞지 않다(모르는 인자 거부)",
    )
}

async fn get_inbox(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<InboxQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Vec<String>, RelayErr> {
        let mut g = lock(&s)?;
        let tok = guard(&mut g, &h, now, s.limits, Op::Read, "inbox")?;
        let Query(q) = q.map_err(|_| bad_query())?;
        g.db.inbox(&tok, &q.me, q.days.unwrap_or(14), now)
    };
    run().map(ndjson).unwrap_or_else(err)
}

async fn get_whoami(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<MeQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Response, RelayErr> {
        let mut g = lock(&s)?;
        let tok = guard(&mut g, &h, now, s.limits, Op::Read, "whoami")?;
        let Query(q) = q.map_err(|_| bad_query())?;
        let role = g.db.authorize_name(&tok, &q.me)?;
        Ok(Json(serde_json::json!({ "me": q.me, "role": role.as_str() })).into_response())
    };
    run().unwrap_or_else(err)
}

async fn get_msg(State(s): State<AppState>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Response, RelayErr> {
        let mut g = lock(&s)?;
        guard(&mut g, &h, now, s.limits, Op::Read, "show")?;
        if !crate::rules::id_ok(&id) {
            return Err(RelayErr::new(400, "bad_id", "id 형식이 아니다"));
        }
        let l =
            g.db.get_line(&id)?
                .ok_or_else(|| RelayErr::new(404, "not_found", "메시지가 없다"))?;
        Ok(ndjson(vec![l]))
    };
    run().unwrap_or_else(err)
}

async fn get_att(State(s): State<AppState>, h: HeaderMap, Path(id): Path<String>) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Response, RelayErr> {
        let mut g = lock(&s)?;
        guard(&mut g, &h, now, s.limits, Op::Read, "att")?;
        if !crate::rules::id_ok(&id) {
            return Err(RelayErr::new(400, "bad_id", "id 형식이 아니다"));
        }
        let b =
            g.db.get_att(&id)?
                .ok_or_else(|| RelayErr::new(404, "not_found", "첨부가 없다"))?;
        // 글로만 내보낸다(브라우저가 HTML로 해석하지 않게 — 18-8 S6)
        Ok((
            [
                (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            b,
        )
            .into_response())
    };
    run().unwrap_or_else(err)
}

async fn get_thread(State(s): State<AppState>, h: HeaderMap, Path(t): Path<String>) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Vec<String>, RelayErr> {
        let mut g = lock(&s)?;
        guard(&mut g, &h, now, s.limits, Op::Read, "thread")?;
        g.db.thread(&t)
    };
    run().map(ndjson).unwrap_or_else(err)
}

async fn get_lines(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<LinesQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Vec<String>, RelayErr> {
        let mut g = lock(&s)?;
        guard(&mut g, &h, now, s.limits, Op::Read, "lines")?;
        let Query(q) = q.map_err(|_| bad_query())?;
        g.db.lines(q.from.as_deref(), q.to.as_deref())
    };
    run().map(ndjson).unwrap_or_else(err)
}

/// `GET /relay/v1/work/<작업 ID>` — 작업 ID 줄 + 답 사슬(RELAY-WATCH 2단계, 도구 `relay thread --id`).
async fn get_work(State(s): State<AppState>, h: HeaderMap, Path(w): Path<String>) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Vec<String>, RelayErr> {
        let mut g = lock(&s)?;
        let tok = guard(&mut g, &h, now, s.limits, Op::Read, "work")?;
        let minute = now.div_euclid(60_000);
        let e = g.heavy.entry(tok.short).or_insert((minute, 0));
        if e.0 != minute {
            *e = (minute, 0);
        }
        e.1 += 1;
        if e.1 > WORK_PER_MIN {
            return Err(RelayErr::new(
                429,
                "rate",
                "작업 ID 조회 분당 제한을 넘었다 — 잠시 뒤 다시",
            ));
        }
        g.db.work(&w)
    };
    run().map(ndjson).unwrap_or_else(err)
}

/// `GET /relay/v1/hb` — 이름별 마지막 감시 시각 `{"fr","ts"}`(NDJSON, 이름순 — git 모드 `hb/` 줄과 같은 열쇠).
async fn get_hb(State(s): State<AppState>, h: HeaderMap) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Vec<String>, RelayErr> {
        let mut g = lock(&s)?;
        guard(&mut g, &h, now, s.limits, Op::Read, "hb")?;
        Ok(g.db
            .watch_seen()?
            .into_iter()
            .map(|(fr, ts)| serde_json::json!({ "fr": fr, "ts": ts }).to_string())
            .collect())
    };
    run().map(ndjson).unwrap_or_else(err)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitQ {
    me: String,
    /// 지난 응답의 커서. 없으면 바로 지금 커서만 돌려준다(감시를 시작할 때).
    #[serde(default)]
    after: Option<i64>,
    /// 최대 대기(초, 1~50 — 기본 25).
    #[serde(default)]
    wait: Option<u64>,
}

/// 장기 폴링 시작 결과: (이름, 역할, 커서, 대기 초, 자리, 지금 커서).
type WaitStart = (String, crate::rules::Role, Option<i64>, u64, WaitSlot, i64);

/// 기다리는 자리(놓으면 — 응답·연결 끊김 모두 — 수를 줄인다).
struct WaitSlot {
    inner: Arc<Mutex<Inner>>,
    short: String,
}
impl Drop for WaitSlot {
    fn drop(&mut self) {
        // 잠금 독(poison)이어도 수를 줄인다. 이 값은 잠금을 쥐지 않은 곳에서만 놓인다(검토 M1 — 재진입 교착 없음)
        let mut g = match self.inner.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        {
            if let Some(n) = g.waiting.get_mut(&self.short) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    g.waiting.remove(&self.short);
                }
            }
        }
    }
}

/// `GET /relay/v1/wait?me=&after=&wait=` — 감시(사이트 모드 `relay watch`)의 장기 폴링(AB3a-3).
/// `after` 뒤에 나에게 온 줄(내 글·ack 제외)이 생기면 바로, 아니면 `wait`초 뒤 `{"cursor","new"}`를 돌려준다.
/// 줄 내용은 주지 않는다 — 클라이언트는 `new`면 inbox를 본다(본 위치 기록이 중복을 막는다).
async fn get_wait(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<WaitQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    // 1) 인증·검사·자리 잡기(잠금 안, 짧게)
    let start = || -> Result<WaitStart, RelayErr> {
        let mut g = lock(&s)?;
        let tok = guard(&mut g, &h, now, s.limits, Op::Read, "wait")?;
        let Query(q) = q.map_err(|_| bad_query())?;
        let role = g.db.authorize_name(&tok, &q.me)?;
        let wait = q.wait.unwrap_or(WAIT_DEFAULT_S);
        if !(1..=WAIT_MAX_S).contains(&wait) || q.after.is_some_and(|a| a < 0) {
            return Err(bad_query());
        }
        let total: u32 = g.waiting.values().sum();
        let mine = g.waiting.get(&tok.short).copied().unwrap_or(0);
        if mine >= WAIT_PER_TOKEN || total >= WAIT_TOTAL {
            return Err(RelayErr::new(
                429,
                "rate",
                "기다리는 연결이 너무 많다 — 잠시 뒤 다시",
            ));
        }
        // 실패할 수 있는 일을 모두 마친 뒤 자리를 잡는다 — 자리(Drop이 잠금을 잡음)가 잠금보다 먼저 놓여
        // 같은 스레드에서 다시 잠그는 교착이 없게(검토 M1)
        // 감시 시각(RELAY-WATCH 2단계): 이름·토큰·인자·연결 수 제한을 모두 통과한 감시만(명부 이름만 — note_watch, 검토 M1·L3)
        g.db.note_watch(&q.me, now)?;
        let top = g.db.max_seq()?;
        *g.waiting.entry(tok.short.clone()).or_insert(0) += 1;
        let slot = WaitSlot {
            inner: s.inner.clone(),
            short: tok.short.clone(),
        };
        Ok((q.me, role, q.after, wait, slot, top))
    };
    let (me, role, after, wait, _slot, top) = match start() {
        Ok(x) => x,
        Err(e) => return err(e),
    };
    let reply = |cursor: i64, new: bool| -> Response {
        Json(serde_json::json!({ "cursor": cursor, "new": new })).into_response()
    };
    let Some(after) = after else {
        return reply(top, false);
    };
    // 2) 확인 → 없으면 알림을 기다린다(잠금 밖). 구독을 먼저 해 두어 확인과 기다림 사이의 줄을 놓치지 않는다.
    let mut rx = s.tick.subscribe();
    let mut closing = s.closing.subscribe();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(wait);
    loop {
        // 확인 전에 지금 알림을 본 것으로 표시 — 확인 뒤에 온 줄은 반드시 changed()를 깨운다
        rx.borrow_and_update();
        let check = || -> Result<(i64, bool), RelayErr> {
            let g = lock(&s)?;
            let top = g.db.max_seq()?;
            Ok((top, g.db.has_new_for(&me, role, after)?))
        };
        let (top, new) = match check() {
            Ok(x) => x,
            Err(e) => return err(e),
        };
        if new || *closing.borrow_and_update() {
            if !new {
                return reply(top, false);
            }
            // 커서가 지금 최대보다 크면(DB를 되살림) 지금 최대로 돌려 클라이언트가 고치게 한다
            return reply(top, true);
        }
        let woke = tokio::time::timeout_at(deadline, async {
            tokio::select! {
                r = rx.changed() => r.is_ok(),
                _ = closing.changed() => false,
            }
        })
        .await;
        match woke {
            Ok(true) => continue,
            // 시간 끝·서버 멈춤(또는 알림 끊김) — 지금 커서로 "없음"
            _ => return reply(top, false),
        }
    }
}

// ---------- 토론방·주제(설계 15절, AB3b) ----------

/// 토론방·주제 쓰기 공통: 인증·분당 제한(쓰기) → 본문 → 저장 → 감사(대상 id만, 본문 없음).
fn forum_write<B>(
    s: &AppState,
    h: &HeaderMap,
    act: &str,
    body: Result<Json<B>, JsonRejection>,
    f: impl FnOnce(&mut RelayDb, &Tok, B, i64) -> Result<FDone, RelayErr>,
) -> Response {
    let now = (s.clock)();
    let mut g = match lock(s) {
        Ok(g) => g,
        Err(e) => return err(e),
    };
    let tok = match guard(&mut g, h, now, s.limits, Op::Write, act) {
        Ok(t) => t,
        Err(e) => return err(e),
    };
    let (acct, role) = (tok.acct.to_string(), tok.role.as_str());
    let b = match body {
        Ok(Json(b)) => b,
        Err(_) => {
            let _ = g.db.audit(now, &acct, role, act, false, "bad_body", None);
            return err(RelayErr::new(
                400,
                "bad_body",
                "본문이 형식에 맞지 않다(모르는 칸·빠진 칸·JSON 오류 — 값은 찍지 않음)",
            ));
        }
    };
    match f(&mut g.db, &tok, b, now) {
        Ok(d) => {
            let code = if d.dup { "dup" } else { "ok" };
            let r = match &d.sub {
                Some(x) => format!("{} {x}", d.id),
                None => d.id.clone(),
            };
            if let Err(e) = g.db.audit(now, &acct, role, act, true, code, Some(&r)) {
                return err(e);
            }
            (StatusCode::OK, Json(d)).into_response()
        }
        Err(e) => {
            let _ = g.db.audit(now, &acct, role, act, false, e.code, None);
            err(e)
        }
    }
}

async fn post_topic_new(
    State(s): State<AppState>,
    h: HeaderMap,
    body: Result<Json<TopicNew>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "topic_new", body, |db, t, b, now| {
        db.topic_new(t, &b, now)
    })
}

async fn post_topic_sum(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(tp): Path<String>,
    body: Result<Json<TopicSum>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "topic_sum", body, |db, t, b, now| {
        topic_path(&tp)?;
        db.topic_sum(t, &tp, &b, now)
    })
}

async fn post_topic_ask(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(tp): Path<String>,
    body: Result<Json<TopicAsk>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "topic_ask", body, |db, t, b, now| {
        topic_path(&tp)?;
        db.topic_ask(t, &tp, &b, now)
    })
}

fn topic_path(t: &str) -> Result<(), RelayErr> {
    if crate::forum::topic_ok(t) {
        Ok(())
    } else {
        Err(RelayErr::new(400, "bad_topic", "주제 형식: T-<짧은 이름>"))
    }
}

async fn post_room_new(
    State(s): State<AppState>,
    h: HeaderMap,
    body: Result<Json<RoomNew>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "forum_new", body, |db, t, b, now| {
        db.room_new(t, &b, now)
    })
}

async fn post_room_post(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(d): Path<String>,
    body: Result<Json<RoomPost>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "forum_post", body, |db, t, b, now| {
        db.room_post(t, &d, &b, now)
    })
}

async fn post_room_sum(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(d): Path<String>,
    body: Result<Json<RoomSum>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "forum_sum", body, |db, t, b, now| {
        db.room_sum(t, &d, &b, now)
    })
}

async fn post_room_dec(
    State(s): State<AppState>,
    h: HeaderMap,
    Path(d): Path<String>,
    body: Result<Json<RoomDec>, JsonRejection>,
) -> Response {
    forum_write(&s, &h, "forum_dec", body, |db, t, b, now| {
        db.room_dec(t, &d, &b, now)
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FilesQ {
    #[serde(default)]
    room: Option<String>,
    #[serde(default)]
    topic: Option<String>,
}

/// 토론방·주제 파일(git 모드와 같은 배치) — NDJSON `{"p": 경로, "b": 내용}`. 이 토큰에 가림을 적용한다.
/// 범위: 없음 = 목록(최근 방·주제의 meta·상태 줄), `?room=D-…` = 방 하나 전부, `?topic=T-…` = 주제 하나(검토 M3).
async fn get_forum_files(
    State(s): State<AppState>,
    h: HeaderMap,
    q: Result<Query<FilesQ>, QueryRejection>,
) -> Response {
    let now = (s.clock)();
    let run = || -> Result<Vec<String>, RelayErr> {
        let mut g = lock(&s)?;
        let tok = guard(&mut g, &h, now, s.limits, Op::Read, "forum_files")?;
        let Query(q) = q.map_err(|_| bad_query())?;
        let scope = match (&q.room, &q.topic) {
            (None, None) => Scope::List,
            (Some(d), None) if crate::forum::room_ok(d) => Scope::Room(d),
            (None, Some(t)) if crate::forum::topic_ok(t) => Scope::Topic(t),
            _ => return Err(bad_query()),
        };
        let files = g.db.forum_files(View::Agent(&tok, scope))?;
        files
            .into_iter()
            .map(|(p, b)| {
                serde_json::to_string(&serde_json::json!({ "p": p, "b": b }))
                    .map_err(|_| RelayErr::new(500, "encode", "줄을 만들 수 없다"))
            })
            .collect()
    };
    run().map(ndjson).unwrap_or_else(err)
}
