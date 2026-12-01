//! 토론방(Forum)·주제(Topic) — 설계(docs/concepts.md)(AB3b). 작업 메시지와 저장·받기가 따로다.
//!
//! - 저장은 `relay.db`의 추가 전용 표(`topic`·`topic_log`·`room`·`room_post`·`fop`) — 고치기·지우기를 트리거가 막는다.
//! - 줄 꼴은 git 모드(`tools/relay/relay` 6-1절)와 **같다**: 토론방 `meta.json`·`posts.jsonl`·`sum-<n>.md`·`dec.md`,
//!   주제 `meta.json`·`log.jsonl`·`summary-<n>.md`. 그래서 [`RelayDb::forum_files`]가 내보낸 파일을 도구가 그대로 펼쳐
//!   git 모드 표시 코드로 돌고(같은 출력), 백업(`relay` 브랜치 `forum/`·`topic/`)도 같은 함수로 만든다.
//! - 권한(서버가 강제, 15-5·15-7절): 토론방 만들기·`sum`·`dec`·주제 만들기·주제 요약은 **지휘 토큰**만
//!   (`sum`·`dec`는 그 방 진행자, 주제 요약은 담당이나 그 주제 방의 진행자), 글은 **초대받은 참가자**만(초대 밖은 읽기만),
//!   주제 재검토 요청(`q`·`obj`)은 누구나(초대 없이). 닫힌 방(`decided`·`parked`·`dropped`)에는 글을 못 쓴다.
//! - 가림(`blind`): 서버가 내보낼 때 가린다(git 모드는 표시만 가림). 같은 계정·같은 역할 토큰은 이름을 바꿔 쓸 수 있으므로
//!   (같은 토큰 안의 이름은 자기 신고 — 18-4절) 반론자가 첫 `obj`를 쓰기 전까지 **그 반론자와 같은 계정·역할의 토큰 전체**에
//!   `prop`의 결론 칸(`c`)을 가린다.
//! - 재전송: `cid`가 같은 쓰기는 한 번만(같은 결과를 `dup:true`로), 다른 내용이면 409.

use crate::db::{insert_msg, Checked, NewMsg, RelayDb, RelayErr, Tok};
use crate::rules::{self, Role, MAX_REFS, MAX_S, MAX_TO};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// 토론 글 상한(바이트, 15-2).
pub const MAX_POST: usize = 1500;
/// 토론방 현재 요약·결론 상한(15-3).
pub const MAX_SUM: usize = 2048;
/// 주제 요약 상한(15-7).
pub const MAX_TOPIC: usize = 3072;
/// 한 방의 토론 글 상한(`sum`·`dec`는 따로 — 글이 차도 진행자는 요약·결론으로 닫을 수 있다, 검토 M2).
pub const MAX_ROOM_POSTS: usize = 1000;
/// 한 방에서 토큰 칸 하나(계정·역할 — 이름은 역할 안 자기 신고)가 쓸 수 있는 토론 글 상한(참가자 한 명이 방 글 상한을 혼자 채우지 못하게 — RELAY-AB3b-L ③).
pub const MAX_ROOM_POSTS_PER_NAME: usize = 200;
/// 한 방의 현재 요약 판 상한.
pub const MAX_ROOM_SUMS: usize = 200;
/// 주제 재검토 요청(`q`·`obj`): 주제·계정·역할(토큰 칸)마다 하루(KST) 상한 — 이름은 역할 안에서 자기 신고라 토큰 칸으로 센다(검토 M2).
pub const MAX_ASKS_PER_DAY: usize = 50;
/// 주제 요약 판: 주제·계정마다 하루 상한 — 담당 계정의 몫(진행자 몫과 따로 센다, RELAY-AB3b-L ①).
pub const MAX_TOPIC_SUMS_PER_DAY: usize = 200;
/// 담당 계정이 아닌 진행자(다른 계정)의 주제 요약 하루 상한(주제·계정마다 — 담당 몫을 쓰지 않는다).
pub const MAX_TOPIC_SUMS_MOD_PER_DAY: usize = 20;
/// 계정마다 하루(KST) 새 주제·새 토론방 상한(전체 합이 아니라 계정별 — 한 계정이 남을 막지 못하게, 검토 M2).
pub const MAX_TOPICS_PER_ACCT_DAY: usize = 30;
pub const MAX_ROOMS_PER_ACCT_DAY: usize = 100;
/// 도구 읽기(`GET /forum/files` 목록)에 싣는 최근 방·주제 수, 주제마다 싣는 요약 뒤 재검토 요청 수(응답 크기 상한 — 검토 M3).
pub const LIST_ROOMS: usize = 1000;
pub const LIST_TOPICS: usize = 500;
pub const LIST_ASKS: usize = 200;
/// 가린 결론 칸에 서버가 넣는 값(도구가 이 값을 보면 "결론 가림"으로 보인다).
pub const MASKED: &str = "⟨가림⟩";

pub(crate) const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS topic(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  ts INTEGER NOT NULL,
  ow TEXT NOT NULL,
  meta TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS topic_log(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  topic TEXT NOT NULL,
  lid TEXT NOT NULL,
  ts INTEGER NOT NULL,
  fr TEXT NOT NULL,
  k TEXT NOT NULL,
  d TEXT,
  n INTEGER,
  ow TEXT,
  md TEXT,
  line TEXT NOT NULL,
  UNIQUE(topic, lid)
);
CREATE TABLE IF NOT EXISTS room(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  ts INTEGER NOT NULL,
  topic TEXT NOT NULL,
  mod TEXT NOT NULL,
  people TEXT NOT NULL,
  blind TEXT NOT NULL,
  rounds INTEGER NOT NULL,
  meta TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS room_topic ON room(topic);
CREATE TABLE IF NOT EXISTS room_post(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  room TEXT NOT NULL,
  pid TEXT NOT NULL,
  ts INTEGER NOT NULL,
  fr TEXT NOT NULL,
  k TEXT NOT NULL,
  st TEXT,
  rd INTEGER,
  n INTEGER,
  md TEXT,
  line TEXT NOT NULL,
  masked TEXT,
  UNIQUE(room, pid)
);
CREATE TABLE IF NOT EXISTS fop(
  fr TEXT NOT NULL,
  cid TEXT NOT NULL,
  chash TEXT NOT NULL,
  res TEXT NOT NULL,
  PRIMARY KEY(fr, cid)
);
CREATE TRIGGER IF NOT EXISTS topic_no_upd BEFORE UPDATE ON topic BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS topic_no_del BEFORE DELETE ON topic BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS topic_log_no_upd BEFORE UPDATE ON topic_log BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS topic_log_no_del BEFORE DELETE ON topic_log BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS room_no_upd BEFORE UPDATE ON room BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS room_no_del BEFORE DELETE ON room BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS room_post_no_upd BEFORE UPDATE ON room_post BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS room_post_no_del BEFORE DELETE ON room_post BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS fop_no_upd BEFORE UPDATE ON fop BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS fop_no_del BEFORE DELETE ON fop BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
"#;

fn bad(status: u16, code: &'static str, msg: impl Into<String>) -> RelayErr {
    RelayErr::new(status, code, msg)
}

/// 주제 이름(`T-<짧은 이름>`).
pub fn topic_ok(t: &str) -> bool {
    let b = t.as_bytes();
    t.len() >= 3
        && t.len() <= 42
        && t.starts_with("T-")
        && (b[2].is_ascii_lowercase() || b[2].is_ascii_digit())
        && b[2..]
            .iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && rules::secret_reason(t).is_none()
}

/// 토론방 id(`D-YYYYMMDD-NN`, git 모드는 끝에 `-g`).
pub fn room_ok(d: &str) -> bool {
    let Some(rest) = d.strip_prefix("D-") else {
        return false;
    };
    let rest = rest.strip_suffix("-g").unwrap_or(rest);
    let mut it = rest.splitn(2, '-');
    let (Some(day), Some(n)) = (it.next(), it.next()) else {
        return false;
    };
    day.len() == 8
        && day.bytes().all(|c| c.is_ascii_digit())
        && n.len() >= 2
        && n.len() <= 6
        && n.bytes().all(|c| c.is_ascii_digit())
}

fn pid_ok(p: &str) -> bool {
    p.len() >= 4
        && p.len() <= 10
        && p.starts_with('p')
        && p[1..].bytes().all(|c| c.is_ascii_digit())
}

// ---------- 요청 본문(모르는 칸 거부) ----------

/// `POST /relay/v1/topic`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TopicNew {
    pub fr: String,
    pub id: String,
    pub s: String,
    #[serde(default)]
    pub ow: Option<String>,
    #[serde(default)]
    pub cid: Option<String>,
}

/// `POST /relay/v1/topic/:t/sum`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TopicSum {
    pub fr: String,
    pub s: String,
    #[serde(default)]
    pub ow: Option<String>,
    #[serde(default)]
    pub cid: Option<String>,
}

/// `POST /relay/v1/topic/:t/ask`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TopicAsk {
    pub fr: String,
    pub k: String,
    pub s: String,
    #[serde(default, rename = "ref")]
    pub refs: Vec<String>,
    #[serde(default)]
    pub cid: Option<String>,
}

/// `POST /relay/v1/forum`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoomNew {
    pub fr: String,
    pub q: String,
    pub goal: String,
    #[serde(default, rename = "mod")]
    pub moderator: Option<String>,
    pub who: Vec<String>,
    #[serde(default)]
    pub blind: Vec<String>,
    #[serde(default)]
    pub rounds: Option<u32>,
    pub topic: String,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default, rename = "ref")]
    pub refs: Vec<String>,
    #[serde(default)]
    pub prev: Option<String>,
    #[serde(default)]
    pub cid: Option<String>,
}

/// `POST /relay/v1/forum/:d/post`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoomPost {
    pub fr: String,
    pub k: String,
    pub s: String,
    #[serde(default)]
    pub re: Option<String>,
    #[serde(default, rename = "ref")]
    pub refs: Vec<String>,
    #[serde(default)]
    pub c: Option<String>,
    #[serde(default)]
    pub qt: u8,
    #[serde(default)]
    pub cid: Option<String>,
}

/// `POST /relay/v1/forum/:d/sum`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoomSum {
    pub fr: String,
    pub s: String,
    #[serde(default)]
    pub st: Option<String>,
    #[serde(default)]
    pub nx: Vec<String>,
    #[serde(default)]
    pub rd: Option<u32>,
    #[serde(default)]
    pub cid: Option<String>,
}

/// `POST /relay/v1/forum/:d/dec`
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RoomDec {
    pub fr: String,
    pub s: String,
    #[serde(default, rename = "ref")]
    pub refs: Vec<String>,
    #[serde(default)]
    pub cid: Option<String>,
}

/// 쓰기 결과: 방·주제 id, 그 안의 글·기록 id(`p001`·`l001`), 요약 판, 재전송 여부.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct FDone {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sub: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n: Option<u32>,
    #[serde(default)]
    pub dup: bool,
}

// ---------- 저장 줄(git 모드와 같은 열쇠·순서) ----------

#[derive(Serialize)]
struct TopicMeta<'a> {
    id: &'a str,
    ts: i64,
    fr: &'a str,
    s: &'a str,
    ow: &'a str,
}

#[derive(Serialize, Default)]
struct LogLine<'a> {
    id: &'a str,
    ts: i64,
    fr: &'a str,
    k: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    d: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    s: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    n: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ow: Option<&'a str>,
    #[serde(rename = "ref", skip_serializing_if = "<[String]>::is_empty")]
    refs: &'a [String],
}

#[derive(Serialize)]
struct RoomMeta<'a> {
    id: &'a str,
    ts: i64,
    fr: &'a str,
    q: &'a str,
    goal: &'a str,
    #[serde(rename = "mod")]
    moderator: &'a str,
    who: &'a [String],
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    blind: &'a [String],
    rounds: u32,
    topic: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<&'a str>,
    #[serde(rename = "ref", skip_serializing_if = "<[String]>::is_empty")]
    refs: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    prev: Option<&'a str>,
}

#[derive(Serialize, Default)]
struct PostLine<'a> {
    id: &'a str,
    ts: i64,
    fr: &'a str,
    k: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    s: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    re: Option<&'a str>,
    #[serde(rename = "ref", skip_serializing_if = "<[String]>::is_empty")]
    refs: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    c: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    n: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    st: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rd: Option<u32>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    nx: &'a [String],
    #[serde(skip_serializing_if = "is_zero")]
    qt: u8,
}
fn is_zero(v: &u8) -> bool {
    *v == 0
}

fn enc<T: Serialize>(v: &T) -> Result<String, RelayErr> {
    serde_json::to_string(v).map_err(|_| bad(500, "encode", "줄을 만들 수 없다"))
}

/// 방 상태(글에서 계산 — git 모드 `room_state`와 같은 규칙).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomState {
    pub st: String,
    pub rounds: u32,
    pub last_sum: u32,
    pub moderator: String,
    pub topic: String,
    pub people: Vec<String>,
    pub blind: Vec<String>,
}

/// 도구 읽기 범위(검토 M3 — 전부를 한 번에 내보내지 않는다).
#[derive(Clone, Copy, Debug)]
pub enum Scope<'a> {
    /// 목록·쓰기 전 검사: 최근 방·주제의 meta + 상태 줄(`sum`·`dec`)만, 주제 기록은 방·요약 줄 + 마지막 요약 뒤 재검토 요청, 요약 본문 없음.
    List,
    /// 방 하나: meta + 글 전부 + 최신 요약·결론.
    Room(&'a str),
    /// 주제 하나: meta + 기록 + 최신 요약 + 그 주제 방들의 meta·상태 줄.
    Topic(&'a str),
}

/// 내보내기 보는 쪽.
#[derive(Clone, Copy, Debug)]
pub enum View<'a> {
    /// 백업(`relay` 브랜치 `forum/`·`topic/`) — 가리지 않고 모든 판.
    Backup,
    /// 에이전트(도구) — 이 토큰에 가림을 적용, 요약·결론은 최신 판만, 명부 포함, 범위만.
    Agent(&'a Tok, Scope<'a>),
}

fn refs_check(refs: &[String]) -> Result<(), RelayErr> {
    if refs.len() > MAX_REFS {
        return Err(bad(400, "bad_ref", format!("ref: {MAX_REFS}개 넘음")));
    }
    for r in refs {
        rules::check_ref(r)?;
    }
    Ok(())
}

fn cid_check(c: &Option<String>) -> Result<(), RelayErr> {
    match c {
        Some(c) if !rules::cid_ok(c) => Err(bad(400, "bad_cid", "cid 형식(영숫자·- 8~64자)")),
        _ => Ok(()),
    }
}

impl RelayDb {
    /// 지휘 토큰 + 이름(쓰는 이 이름이 이 토큰의 것인가).
    fn need_lead(&self, tok: &Tok, fr: &str, what: &str) -> Result<(), RelayErr> {
        let role = self.authorize_name(tok, fr)?;
        if role != Role::Lead {
            return Err(bad(
                403,
                "lead_only",
                format!("{what}은 지휘만 한다(설계 3·15절)"),
            ));
        }
        Ok(())
    }

    /// 같은 `cid`의 앞 결과(같은 내용이면 그 결과, 다르면 409).
    fn fop_prev(&self, fr: &str, cid: &Option<String>, h: &str) -> Result<Option<FDone>, RelayErr> {
        let Some(c) = cid else { return Ok(None) };
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT chash, res FROM fop WHERE fr = ?1 AND cid = ?2",
                params![fr, c],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((ch, _)) if ch != h => Err(bad(
                409,
                "cid_conflict",
                "같은 cid로 다른 내용 — 새 cid로 보낸다",
            )),
            Some((_, res)) => {
                let mut d: FDone =
                    serde_json::from_str(&res).map_err(|_| bad(500, "db", "저장소 오류"))?;
                d.dup = true;
                Ok(Some(d))
            }
        }
    }

    fn topic_exists(&self, t: &str) -> Result<bool, RelayErr> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM topic WHERE id = ?1")?
            .exists(params![t])?)
    }

    /// 주제의 지금 담당(meta의 ow → 요약 판의 ow로 바뀜).
    pub fn topic_owner(&self, t: &str) -> Result<Option<String>, RelayErr> {
        let base: Option<String> = self
            .conn
            .query_row("SELECT ow FROM topic WHERE id = ?1", params![t], |r| {
                r.get(0)
            })
            .optional()?;
        let Some(base) = base else { return Ok(None) };
        let last: Option<String> = self
            .conn
            .query_row(
                "SELECT ow FROM topic_log WHERE topic = ?1 AND k = 'sum' AND ow IS NOT NULL ORDER BY seq DESC LIMIT 1",
                params![t],
                |r| r.get(0),
            )
            .optional()?;
        Ok(Some(last.unwrap_or(base)))
    }

    /// 방 상태(없으면 None).
    pub fn room_state(&self, d: &str) -> Result<Option<RoomState>, RelayErr> {
        let row: Option<(String, String, String, String, u32)> = self
            .conn
            .query_row(
                "SELECT topic, mod, people, blind, rounds FROM room WHERE id = ?1",
                params![d],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((topic, moderator, people, blind, mut rounds)) = row else {
            return Ok(None);
        };
        let mut st = "open".to_string();
        let mut last_sum = 0u32;
        let mut decided = false;
        let mut q = self
            .conn
            .prepare("SELECT k, st, rd, n FROM room_post WHERE room = ?1 AND k IN ('sum','dec') ORDER BY seq")?;
        let rows = q.query_map(params![d], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<u32>>(2)?,
                r.get::<_, Option<u32>>(3)?,
            ))
        })?;
        for row in rows {
            let (k, s, rd, n) = row?;
            if k == "dec" {
                decided = true;
            } else {
                last_sum = n.unwrap_or(last_sum);
                if let Some(s) = s {
                    st = s;
                }
                if let Some(rd) = rd {
                    rounds = rd;
                }
            }
        }
        if decided {
            st = "decided".into();
        }
        let split = |s: &str| -> Vec<String> {
            s.split(',')
                .filter(|x| !x.is_empty())
                .map(String::from)
                .collect()
        };
        Ok(Some(RoomState {
            st,
            rounds,
            last_sum,
            moderator,
            topic,
            people: split(&people),
            blind: split(&blind),
        }))
    }

    fn count(&self, sql: &str, p: &str) -> Result<usize, RelayErr> {
        let n: i64 = self.conn.query_row(sql, params![p], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    /// 이름이 명부에 있거나 하위 이름인가.
    fn known_name(&self, n: &str) -> Result<bool, RelayErr> {
        Ok(rules::name_ok(n) && self.role_of(n)?.is_some())
    }

    /// 알림 note 검사(초대·차례) — 메시지 규칙 그대로.
    fn note(
        &self,
        tok: &Tok,
        fr: &str,
        to: Vec<String>,
        room: &str,
        s: String,
    ) -> Result<Option<(NewMsg, Checked)>, RelayErr> {
        if to.is_empty() {
            return Ok(None);
        }
        let m = NewMsg {
            fr: fr.to_string(),
            to,
            k: "note".into(),
            t: room.to_string(),
            s,
            ..Default::default()
        };
        let c = self.check_msg(tok, &m)?;
        Ok(Some((m, c)))
    }

    // ---------- 주제 ----------

    /// 주제 만들기(지휘만).
    pub fn topic_new(&mut self, tok: &Tok, m: &TopicNew, now: i64) -> Result<FDone, RelayErr> {
        self.need_lead(tok, &m.fr, "주제 만들기")?;
        cid_check(&m.cid)?;
        let h = op_hash("topic_new", "", m);
        if let Some(d) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(d);
        }
        if !topic_ok(&m.id) {
            return Err(bad(
                400,
                "bad_topic",
                "주제 형식: T-<짧은 이름>(소문자·숫자·-, 40자 안), 비밀 모양 금지",
            ));
        }
        rules::check_text("설명", &m.s, MAX_S, false)?;
        let ow = m.ow.clone().unwrap_or_else(|| m.fr.clone());
        if !rules::name_ok(&ow) || self.role_of(&ow)? != Some(Role::Lead) {
            return Err(bad(400, "bad_owner", "주제 담당은 명부의 지휘여야 한다"));
        }
        if self.topic_exists(&m.id)? {
            return Err(bad(409, "exists", "이미 있는 주제"));
        }
        let day0 = crate::db::kst_day_start_pub(now);
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM topic WHERE ts >= ?1 AND substr(json_extract(meta, '$.fr'), 1, 1) = ?2",
            params![day0, tok.acct.to_string()],
            |r| r.get(0),
        )?;
        if n as usize >= MAX_TOPICS_PER_ACCT_DAY {
            return Err(bad(429, "cap", "계정의 하루 주제 수 상한"));
        }
        let meta = enc(&TopicMeta {
            id: &m.id,
            ts: now,
            fr: &m.fr,
            s: &m.s,
            ow: &ow,
        })?;
        let done = FDone {
            id: m.id.clone(),
            ..Default::default()
        };
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO topic(id, ts, ow, meta) VALUES (?1, ?2, ?3, ?4)",
            params![m.id, now, ow, meta],
        )?;
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    /// 주제 요약 새 판(지휘 — 담당이나 그 주제 방의 진행자).
    pub fn topic_sum(
        &mut self,
        tok: &Tok,
        t: &str,
        m: &TopicSum,
        now: i64,
    ) -> Result<FDone, RelayErr> {
        self.need_lead(tok, &m.fr, "주제 요약 쓰기")?;
        cid_check(&m.cid)?;
        let h = op_hash("topic_sum", t, m);
        if let Some(d) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(d);
        }
        let Some(cur) = self.topic_owner(t)? else {
            return Err(bad(404, "no_topic", "주제가 없다"));
        };
        // 담당 계정의 지휘(역할 안 이름은 자기 신고 — 18-4), 또는 그 주제에서 지금 진행 중인 방이나
        // 마지막 주제 요약 뒤에 결정한 방의 진행자(15-7 "dec로 닫을 때 진행자가 새로 쓴다") — 검토 M1
        let owner_acct = cur.starts_with(tok.acct);
        if !owner_acct && !self.mod_may_sum(t, &m.fr)? {
            return Err(bad(
                403,
                "not_owner",
                "주제 요약은 담당 계정 지휘나 그 주제에서 진행 중·막 결정한 방의 진행자만 쓴다(15-7)",
            ));
        }
        if m.ow.is_some() && !owner_acct {
            return Err(bad(
                403,
                "not_owner",
                "주제 담당 바꾸기는 지금 담당 계정의 지휘만",
            ));
        }
        rules::check_text("주제 요약", &m.s, MAX_TOPIC, false)?;
        if let Some(o) = &m.ow {
            if !rules::name_ok(o) || self.role_of(o)? != Some(Role::Lead) {
                return Err(bad(400, "bad_owner", "주제 담당은 명부의 지휘여야 한다"));
            }
        }
        // 하루 상한은 쓰는 계정마다 따로(담당 계정 200 · 다른 계정 진행자 20) — 진행자가 담당의 몫을 다 쓰지 못하게(RELAY-AB3b-L ①)
        let day0 = crate::db::kst_day_start_pub(now);
        let used: i64 = self.conn.query_row(
            "SELECT count(*) FROM topic_log WHERE topic = ?1 AND k = 'sum' AND ts >= ?2 AND substr(fr, 1, 1) = ?3",
            params![t, day0, tok.acct.to_string()],
            |r| r.get(0),
        )?;
        let cap = if owner_acct {
            MAX_TOPIC_SUMS_PER_DAY
        } else {
            MAX_TOPIC_SUMS_MOD_PER_DAY
        };
        if used.max(0) as usize >= cap {
            return Err(bad(429, "cap", "주제 요약 판의 하루 상한(계정마다)"));
        }
        let tx = self.conn.transaction()?;
        let n: u32 = tx.query_row(
            "SELECT coalesce(max(n), 0) + 1 FROM topic_log WHERE topic = ?1 AND k = 'sum'",
            params![t],
            |r| r.get(0),
        )?;
        let lid = next_local(&tx, "topic_log", "topic", "lid", t, 'l')?;
        let line = enc(&LogLine {
            id: &lid,
            ts: now,
            fr: &m.fr,
            k: "sum",
            n: Some(n),
            ow: m.ow.as_deref(),
            ..Default::default()
        })?;
        tx.execute(
            "INSERT INTO topic_log(topic, lid, ts, fr, k, n, ow, md, line) VALUES (?1, ?2, ?3, ?4, 'sum', ?5, ?6, ?7, ?8)",
            params![t, lid, now, m.fr, n, m.ow, m.s, line],
        )?;
        let done = FDone {
            id: t.to_string(),
            sub: Some(lid),
            n: Some(n),
            dup: false,
        };
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    /// 주제 재검토 요청·질문(누구나 — 초대 없이, 15-7).
    pub fn topic_ask(
        &mut self,
        tok: &Tok,
        t: &str,
        m: &TopicAsk,
        now: i64,
    ) -> Result<FDone, RelayErr> {
        self.authorize_name(tok, &m.fr)?;
        cid_check(&m.cid)?;
        let h = op_hash("topic_ask", t, m);
        if let Some(d) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(d);
        }
        if !matches!(m.k.as_str(), "q" | "obj") {
            return Err(bad(
                400,
                "bad_kind",
                "주제에는 q(질문)·obj(재검토 요청)만(15-7)",
            ));
        }
        if !self.topic_exists(t)? {
            return Err(bad(404, "no_topic", "주제가 없다"));
        }
        rules::check_text("글", &m.s, MAX_POST, false)?;
        if m.k == "obj" && m.refs.is_empty() {
            return Err(bad(
                400,
                "need_ref",
                "obj(재검토 요청)는 새 근거(ref)가 필요하다(15-7)",
            ));
        }
        refs_check(&m.refs)?;
        let day0 = crate::db::kst_day_start_pub(now);
        let sub_glob = format!("{}-c-*", tok.acct);
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM topic_log WHERE topic = ?1 AND k IN ('q','obj') AND ts >= ?2
               AND substr(fr, 1, 1) = ?3 AND (fr GLOB ?4) = ?5",
            params![
                t,
                day0,
                tok.acct.to_string(),
                sub_glob,
                (tok.role == Role::Sub) as i64
            ],
            |r| r.get(0),
        )?;
        if n as usize >= MAX_ASKS_PER_DAY {
            return Err(bad(
                429,
                "cap",
                "이 주제의 하루 재검토 요청 상한(계정·역할마다)",
            ));
        }
        let tx = self.conn.transaction()?;
        let lid = next_local(&tx, "topic_log", "topic", "lid", t, 'l')?;
        let line = enc(&LogLine {
            id: &lid,
            ts: now,
            fr: &m.fr,
            k: &m.k,
            s: Some(&m.s),
            refs: &m.refs,
            ..Default::default()
        })?;
        tx.execute(
            "INSERT INTO topic_log(topic, lid, ts, fr, k, line) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![t, lid, now, m.fr, m.k, line],
        )?;
        let done = FDone {
            id: t.to_string(),
            sub: Some(lid),
            n: None,
            dup: false,
        };
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    /// 이 이름이 이 주제에서 진행 중인 방(`open`·`converging`)이나 마지막 주제 요약 뒤에 결정한 방의 진행자인가.
    fn mod_may_sum(&self, t: &str, fr: &str) -> Result<bool, RelayErr> {
        let rooms: Vec<String> = {
            let mut q = self
                .conn
                .prepare("SELECT id FROM room WHERE topic = ?1 AND mod = ?2")?;
            let v = q
                .query_map(params![t, fr], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            v
        };
        for d in rooms {
            let Some(rs) = self.room_state(&d)? else {
                continue;
            };
            match rs.st.as_str() {
                "open" | "converging" => return Ok(true),
                "decided" => {
                    // dec 줄의 n = 결정 때 그 주제 기록의 마지막 seq(아래 room_dec) — 그 뒤 주제 요약이 없으면 쓴다.
                    // 도구(git 모드 — seq 없음)는 ts로 더 엄격하게 본다(같은 밀리초 요약이 있으면 거부): 도구가 서버보다
                    // 느슨하지 않다(RELAY-AB3b-L ② — 같은 밀리초에서만 다르고, 그때 도구가 거부한다)
                    let snap: i64 = self.conn.query_row(
                        "SELECT coalesce(max(n), 0) FROM room_post WHERE room = ?1 AND k = 'dec'",
                        params![d],
                        |r| r.get(0),
                    )?;
                    let later: bool = self
                        .conn
                        .prepare(
                            "SELECT 1 FROM topic_log WHERE topic = ?1 AND k = 'sum' AND seq > ?2",
                        )?
                        .exists(params![t, snap])?;
                    if !later {
                        return Ok(true);
                    }
                }
                _ => {}
            }
        }
        Ok(false)
    }

    // ---------- 토론방 ----------

    /// 토론방 열기(지휘만) + 주제 기록 `room` 줄 + 초대 note(작업 메시지, 15-5).
    pub fn room_new(&mut self, tok: &Tok, m: &RoomNew, now: i64) -> Result<FDone, RelayErr> {
        self.need_lead(tok, &m.fr, "토론방 열기")?;
        cid_check(&m.cid)?;
        let h = op_hash("room_new", "", m);
        if let Some(d) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(d);
        }
        rules::check_text("질문", &m.q, MAX_S, false)?;
        rules::check_text("목표(goal)", &m.goal, MAX_S, false)?;
        if !self.topic_exists(&m.topic)? {
            return Err(bad(
                400,
                "no_topic",
                "주제가 없다(토론방은 주제 아래 — 15-7)",
            ));
        }
        // 주제 아래 방은 담당 계정의 지휘만 연다(15-7 "진행자(그 주제의 지휘)가 새 토론방을 열지 정한다" — 검토 M1)
        let owner = self.topic_owner(&m.topic)?.unwrap_or_default();
        if !owner.starts_with(tok.acct) {
            return Err(bad(
                403,
                "not_owner",
                "주제 아래 방은 그 주제 담당 계정의 지휘만 연다(15-7)",
            ));
        }
        let moderator = m.moderator.clone().unwrap_or_else(|| m.fr.clone());
        if !rules::name_ok(&moderator) || self.role_of(&moderator)? != Some(Role::Lead) {
            return Err(bad(400, "bad_mod", "진행자는 명부의 지휘여야 한다"));
        }
        if m.who.is_empty() {
            return Err(bad(400, "bad_who", "참가자(who)가 필요하다"));
        }
        let mut people: Vec<String> = Vec::new();
        for x in std::iter::once(&moderator)
            .chain(m.who.iter())
            .chain(m.blind.iter())
        {
            if !self.known_name(x)? {
                return Err(bad(400, "bad_who", "참가자: 명부에 없는 이름·형식"));
            }
            if !people.contains(x) {
                people.push(x.clone());
            }
        }
        if people.len() > MAX_TO {
            return Err(bad(400, "bad_who", "참가자(진행자·가림 포함) 16명 넘음"));
        }
        if m.blind.contains(&moderator) {
            return Err(bad(400, "bad_blind", "진행자는 가림 대상이 될 수 없다"));
        }
        let rounds = m.rounds.unwrap_or(3);
        if !(1..=99).contains(&rounds) {
            return Err(bad(400, "bad_rounds", "rounds는 1~99"));
        }
        if let Some(d) = &m.due {
            if !rules::date_ok(d) {
                return Err(bad(400, "bad_due", "기한(due)은 YYYY-MM-DD"));
            }
        }
        refs_check(&m.refs)?;
        if let Some(p) = &m.prev {
            if !room_ok(p) || self.room_state(p)?.is_none() {
                return Err(bad(400, "bad_prev", "이전 방(prev)이 없다"));
            }
        }
        let day0 = crate::db::kst_day_start_pub(now);
        let n: i64 = self.conn.query_row(
            "SELECT count(*) FROM room WHERE ts >= ?1 AND substr(json_extract(meta, '$.fr'), 1, 1) = ?2",
            params![day0, tok.acct.to_string()],
            |r| r.get(0),
        )?;
        if n as usize >= MAX_ROOMS_PER_ACCT_DAY {
            return Err(bad(429, "cap", "계정의 하루 토론방 수 상한"));
        }
        // 초대: 진행자·참가자·가림 중 나 말고(15-5) — 메시지 규칙으로 미리 검사
        let invite: Vec<String> = people.iter().filter(|x| **x != m.fr).cloned().collect();
        let date = crate::db::kst_date(now).replace('-', "");
        let prefix = format!("D-{date}-");
        let last: u32 = {
            let mut q = self
                .conn
                .prepare("SELECT id FROM room WHERE substr(id, 1, ?1) = ?2")?;
            let ids = q
                .query_map(params![prefix.len() as i64, prefix], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            ids.iter()
                .filter_map(|i| i[prefix.len()..].trim_end_matches("-g").parse::<u32>().ok())
                .max()
                .unwrap_or(0)
        };
        if last >= 99_999 {
            return Err(bad(429, "cap", "하루 토론방 번호 상한"));
        }
        let id = format!("{prefix}{:02}", last + 1);
        let note = self.note(
            tok,
            &m.fr,
            invite,
            &id,
            format!("토론방 초대 — relay forum {id}"),
        )?;
        let meta = enc(&RoomMeta {
            id: &id,
            ts: now,
            fr: &m.fr,
            q: &m.q,
            goal: &m.goal,
            moderator: &moderator,
            who: &m.who,
            blind: &m.blind,
            rounds,
            topic: &m.topic,
            due: m.due.as_deref(),
            refs: &m.refs,
            prev: m.prev.as_deref(),
        })?;
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO room(id, ts, topic, mod, people, blind, rounds, meta) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, now, m.topic, moderator, people.join(","), m.blind.join(","), rounds, meta],
        )?;
        let lid = next_local(&tx, "topic_log", "topic", "lid", &m.topic, 'l')?;
        let line = enc(&LogLine {
            id: &lid,
            ts: now,
            fr: &m.fr,
            k: "room",
            d: Some(&id),
            s: Some(&m.q),
            ..Default::default()
        })?;
        tx.execute(
            "INSERT INTO topic_log(topic, lid, ts, fr, k, d, line) VALUES (?1, ?2, ?3, ?4, 'room', ?5, ?6)",
            params![m.topic, lid, now, m.fr, id, line],
        )?;
        if let Some((nm, c)) = note {
            insert_msg(&tx, &nm, c, now)?;
        }
        let done = FDone {
            id: id.clone(),
            ..Default::default()
        };
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    fn open_room(&self, d: &str) -> Result<RoomState, RelayErr> {
        if !room_ok(d) {
            return Err(bad(400, "bad_room", "토론방 id 형식: D-YYYYMMDD-NN"));
        }
        self.room_state(d)?
            .ok_or_else(|| bad(404, "no_room", "토론방이 없다"))
    }

    /// 글 상한(`sum`·`dec`는 셈에서 뺀다 — 글이 차도 진행자는 닫을 수 있다).
    fn post_cap(&self, d: &str, tok: &Tok) -> Result<(), RelayErr> {
        // 이름은 역할 안에서 자기 신고(18-4)라 토큰 칸(계정·역할)으로 센다 — 같은 계정 이름 여럿을 돌려 써도 같은 칸(검토 L5)
        let mut q = self.conn.prepare(
            "SELECT fr, count(*) FROM room_post WHERE room = ?1 AND substr(fr, 1, 1) = ?2 AND k NOT IN ('sum','dec') GROUP BY fr",
        )?;
        let rows = q
            .query_map(params![d, tok.acct.to_string()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mine: i64 = rows
            .iter()
            .filter(|(n, _)| name_role(n) == tok.role)
            .map(|(_, c)| *c)
            .sum();
        if mine.max(0) as usize >= MAX_ROOM_POSTS_PER_NAME {
            return Err(bad(
                429,
                "cap",
                "한 방에서 한 토큰 칸(계정·역할)의 글 상한 — 요약을 기다리거나 진행자에게 새 방을 청한다",
            ));
        }
        if self.count(
            "SELECT count(*) FROM room_post WHERE room = ?1 AND k NOT IN ('sum','dec')",
            d,
        )? >= MAX_ROOM_POSTS
        {
            return Err(bad(
                429,
                "cap",
                "한 방의 글 상한 — 진행자가 요약·결론으로 닫는다",
            ));
        }
        Ok(())
    }

    /// 토론 글(초대받은 참가자만, 열린 방만).
    pub fn room_post(
        &mut self,
        tok: &Tok,
        d: &str,
        m: &RoomPost,
        now: i64,
    ) -> Result<FDone, RelayErr> {
        self.authorize_name(tok, &m.fr)?;
        cid_check(&m.cid)?;
        let h = op_hash("room_post", d, m);
        if let Some(x) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(x);
        }
        let rs = self.open_room(d)?;
        if !matches!(
            m.k.as_str(),
            "prop" | "obj" | "evid" | "rev" | "q" | "pos" | "idea"
        ) {
            return Err(bad(
                400,
                "bad_kind",
                "토론 글 종류: prop obj evid rev q pos idea(sum·dec는 따로)",
            ));
        }
        if !matches!(rs.st.as_str(), "open" | "converging") {
            return Err(bad(
                409,
                "closed",
                "닫힌 토론방 — 진행자가 다시 열거나(sum --state open) 결정된 방은 새 방(prev)",
            ));
        }
        if !rs.people.contains(&m.fr) {
            return Err(bad(
                403,
                "not_invited",
                "초대받은 참가자만 쓴다(초대 밖은 읽기만 — 15-5)",
            ));
        }
        rules::check_text("글", &m.s, MAX_POST, false)?;
        if let Some(c) = &m.c {
            if m.k != "prop" {
                return Err(bad(400, "bad_claim", "결론 칸(c)은 prop에만"));
            }
            rules::check_text("결론(c)", c, MAX_POST, false)?;
            if m.s.len() + c.len() > MAX_POST {
                return Err(bad(
                    400,
                    "too_long",
                    format!("글+결론이 {MAX_POST}바이트 넘음"),
                ));
            }
        }
        if m.qt > 1 {
            return Err(bad(400, "bad_flag", "qt는 0 또는 1"));
        }
        if m.k == "evid" && m.refs.is_empty() {
            return Err(bad(
                400,
                "need_ref",
                "evid는 실데이터 위치(ref)가 필요하다(15-2)",
            ));
        }
        if m.k == "obj" && m.refs.is_empty() && m.re.is_none() {
            return Err(bad(
                400,
                "need_ref",
                "obj는 근거(ref) 또는 반론할 글(re)이 필요하다(15-2)",
            ));
        }
        if m.k == "pos" && !["찬", "반", "조건부"].iter().any(|p| m.s.starts_with(p)) {
            return Err(bad(
                400,
                "bad_pos",
                "pos는 '찬'·'반'·'조건부'로 시작한다(15-2)",
            ));
        }
        refs_check(&m.refs)?;
        if let Some(re) = &m.re {
            let ok = pid_ok(re)
                && self
                    .conn
                    .prepare("SELECT 1 FROM room_post WHERE room = ?1 AND pid = ?2")?
                    .exists(params![d, re])?;
            if !ok {
                return Err(bad(400, "bad_re", "re는 이 방의 글 id(p001)"));
            }
        }
        self.post_cap(d, tok)?;
        let tx = self.conn.transaction()?;
        let pid = next_local(&tx, "room_post", "room", "pid", d, 'p')?;
        let mk = |c: Option<&str>| {
            enc(&PostLine {
                id: &pid,
                ts: now,
                fr: &m.fr,
                k: &m.k,
                s: Some(&m.s),
                re: m.re.as_deref(),
                refs: &m.refs,
                c,
                qt: m.qt,
                ..Default::default()
            })
        };
        let line = mk(m.c.as_deref())?;
        let masked = if m.c.is_some() {
            Some(mk(Some(MASKED))?)
        } else {
            None
        };
        tx.execute(
            "INSERT INTO room_post(room, pid, ts, fr, k, line, masked) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![d, pid, now, m.fr, m.k, line, masked],
        )?;
        let done = FDone {
            id: d.to_string(),
            sub: Some(pid),
            n: None,
            dup: false,
        };
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    /// 현재 요약(진행자만) — 상태·라운드 상한·다음 차례(note).
    pub fn room_sum(
        &mut self,
        tok: &Tok,
        d: &str,
        m: &RoomSum,
        now: i64,
    ) -> Result<FDone, RelayErr> {
        self.need_lead(tok, &m.fr, "현재 요약(sum)")?;
        cid_check(&m.cid)?;
        let h = op_hash("room_sum", d, m);
        if let Some(x) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(x);
        }
        let rs = self.open_room(d)?;
        if rs.moderator != m.fr {
            return Err(bad(403, "not_mod", "현재 요약(sum)은 진행자만 쓴다(15-2)"));
        }
        if rs.st == "decided" {
            return Err(bad(409, "closed", "결정된 방 — 이어가려면 새 방(prev)"));
        }
        rules::check_text("요약", &m.s, MAX_SUM, false)?;
        if let Some(st) = &m.st {
            if !matches!(st.as_str(), "open" | "converging" | "parked" | "dropped") {
                return Err(bad(
                    400,
                    "bad_state",
                    "st는 open|converging|parked|dropped(decided는 dec)",
                ));
            }
        }
        if let Some(rd) = m.rd {
            if !(1..=99).contains(&rd) {
                return Err(bad(400, "bad_rounds", "rd는 1~99"));
            }
        }
        if m.nx.len() > MAX_TO {
            return Err(bad(400, "bad_to", "다음 차례 16명 넘음"));
        }
        for x in &m.nx {
            // 다음 차례는 그 방 참가자만(방 밖에 알림을 보내지 않는다 — 검토 L3)
            if !rs.people.contains(x) {
                return Err(bad(400, "bad_to", "다음 차례: 그 방 참가자만"));
            }
        }
        if self.count(
            "SELECT count(*) FROM room_post WHERE room = ?1 AND k = 'sum'",
            d,
        )? >= MAX_ROOM_SUMS
        {
            return Err(bad(429, "cap", "한 방의 요약 판 상한"));
        }
        let note = self.note(
            tok,
            &m.fr,
            m.nx.clone(),
            d,
            format!("토론 차례 — relay forum {d}"),
        )?;
        let tx = self.conn.transaction()?;
        let n: u32 = tx.query_row(
            "SELECT coalesce(max(n), 0) + 1 FROM room_post WHERE room = ?1 AND k = 'sum'",
            params![d],
            |r| r.get(0),
        )?;
        let pid = next_local(&tx, "room_post", "room", "pid", d, 'p')?;
        let line = enc(&PostLine {
            id: &pid,
            ts: now,
            fr: &m.fr,
            k: "sum",
            n: Some(n),
            st: m.st.as_deref(),
            rd: m.rd,
            nx: &m.nx,
            ..Default::default()
        })?;
        tx.execute(
            "INSERT INTO room_post(room, pid, ts, fr, k, st, rd, n, md, line) VALUES (?1, ?2, ?3, ?4, 'sum', ?5, ?6, ?7, ?8, ?9)",
            params![d, pid, now, m.fr, m.st, m.rd, n, m.s, line],
        )?;
        if let Some((nm, c)) = note {
            insert_msg(&tx, &nm, c, now)?;
        }
        let done = FDone {
            id: d.to_string(),
            sub: Some(pid),
            n: Some(n),
            dup: false,
        };
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    /// 결론(진행자만) — 방이 `decided`로 닫힌다(15-4).
    pub fn room_dec(
        &mut self,
        tok: &Tok,
        d: &str,
        m: &RoomDec,
        now: i64,
    ) -> Result<FDone, RelayErr> {
        self.need_lead(tok, &m.fr, "결론(dec)")?;
        cid_check(&m.cid)?;
        let h = op_hash("room_dec", d, m);
        if let Some(x) = self.fop_prev(&m.fr, &m.cid, &h)? {
            return Ok(x);
        }
        let rs = self.open_room(d)?;
        if rs.moderator != m.fr {
            return Err(bad(403, "not_mod", "결론(dec)은 진행자만 쓴다(15-2)"));
        }
        if rs.st == "decided" {
            return Err(bad(409, "closed", "이미 결정된 방"));
        }
        rules::check_text("결론", &m.s, MAX_SUM, false)?;
        refs_check(&m.refs)?;
        let tx = self.conn.transaction()?;
        let pid = next_local(&tx, "room_post", "room", "pid", d, 'p')?;
        let line = enc(&PostLine {
            id: &pid,
            ts: now,
            fr: &m.fr,
            k: "dec",
            refs: &m.refs,
            ..Default::default()
        })?;
        // n = 결정 때 그 주제 기록의 마지막 seq(진행자가 dec 뒤 주제 요약 한 판을 쓸 수 있는지 가린다 — 검토 M1). 줄에는 싣지 않음
        let snap: i64 = tx.query_row(
            "SELECT coalesce(max(seq), 0) FROM topic_log WHERE topic = ?1",
            params![rs.topic],
            |r| r.get(0),
        )?;
        tx.execute(
            "INSERT INTO room_post(room, pid, ts, fr, k, n, md, line) VALUES (?1, ?2, ?3, ?4, 'dec', ?5, ?6, ?7)",
            params![d, pid, now, m.fr, snap, m.s, line],
        )?;
        let done = FDone {
            id: d.to_string(),
            sub: Some(pid),
            n: None,
            dup: false,
        };
        fop_put(&tx, &m.fr, &m.cid, &h, &done)?;
        tx.commit()?;
        Ok(done)
    }

    // ---------- 내보내기(도구 읽기·백업) ----------

    /// git 모드와 같은 파일 배치로 내보낸다: (경로, 내용). 경로는 `roster.toml`(에이전트만)·`topic/<T>/…`·`forum/<D>/…`.
    /// 백업은 전부(모든 판·가림 없음), 에이전트는 범위만(검토 M3 — 응답 크기를 한 방·한 주제·최근 목록으로 묶는다).
    pub fn forum_files(&self, view: View<'_>) -> Result<Vec<(String, String)>, RelayErr> {
        let (tok, scope) = match view {
            View::Backup => (None, None),
            View::Agent(t, s) => (Some(t), Some(s)),
        };
        let backup = tok.is_none();
        let mut out = Vec::new();
        if !backup {
            let mut r = String::new();
            for (n, role) in self.roster_list()? {
                r.push_str(&format!("[[p]]\nname = \"{n}\"\nrole = \"{role}\"\n"));
            }
            out.push(("roster.toml".to_string(), r));
        }
        // 실을 주제·방(이 순서로 — 오래된 것부터)
        let ids =
            |sql: &str, p: Option<&str>, lim: usize| -> Result<Vec<(String, String)>, RelayErr> {
                let mut q = self.conn.prepare(sql)?;
                let map =
                    |r: &rusqlite::Row<'_>| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?));
                let mut v = match p {
                    Some(p) => q
                        .query_map(params![p, lim as i64], map)?
                        .collect::<Result<Vec<_>, _>>()?,
                    None => q
                        .query_map(params![lim as i64], map)?
                        .collect::<Result<Vec<_>, _>>()?,
                };
                v.reverse();
                Ok(v)
            };
        const ALL: usize = i64::MAX as usize;
        let (topics, rooms) = match scope {
            None => (
                ids(
                    "SELECT id, meta FROM topic ORDER BY seq DESC LIMIT ?1",
                    None,
                    ALL,
                )?,
                ids(
                    "SELECT id, meta FROM room ORDER BY seq DESC LIMIT ?1",
                    None,
                    ALL,
                )?,
            ),
            Some(Scope::List) => (
                ids(
                    "SELECT id, meta FROM topic ORDER BY seq DESC LIMIT ?1",
                    None,
                    LIST_TOPICS,
                )?,
                ids(
                    "SELECT id, meta FROM room ORDER BY seq DESC LIMIT ?1",
                    None,
                    LIST_ROOMS,
                )?,
            ),
            Some(Scope::Room(d)) => (
                Vec::new(),
                ids(
                    "SELECT id, meta FROM room WHERE id = ?1 ORDER BY seq DESC LIMIT ?2",
                    Some(d),
                    1,
                )?,
            ),
            Some(Scope::Topic(t)) => (
                ids(
                    "SELECT id, meta FROM topic WHERE id = ?1 ORDER BY seq DESC LIMIT ?2",
                    Some(t),
                    1,
                )?,
                ids(
                    "SELECT id, meta FROM room WHERE topic = ?1 ORDER BY seq DESC LIMIT ?2",
                    Some(t),
                    LIST_ROOMS,
                )?,
            ),
        };
        // 본문(.md)·글 전부를 싣는가: 백업 = 모든 판, 방 범위 = 그 방 최신, 주제 범위 = 그 주제 최신 요약
        let room_full = backup || matches!(scope, Some(Scope::Room(_)));
        let topic_full = backup || matches!(scope, Some(Scope::Topic(_)));
        for (t, meta) in topics {
            out.push((format!("topic/{t}/meta.json"), format!("{meta}\n")));
            let rows: Vec<(String, String, Option<u32>, Option<String>)> = {
                // 목록 범위는 SQL에서 거른다(방·요약 줄 + 마지막 요약 뒤 최근 요청만, 본문 md 없이 — 재검토 L-a)
                let sql = if backup || topic_full {
                    "SELECT k, line, n, md FROM topic_log WHERE topic = ?1 AND ?2 >= 0 ORDER BY seq"
                } else {
                    "SELECT k, line, n, NULL FROM topic_log WHERE topic = ?1 AND (k IN ('room','sum') OR seq IN (
                       SELECT seq FROM topic_log WHERE topic = ?1 AND k IN ('q','obj')
                         AND seq > (SELECT coalesce(max(seq), 0) FROM topic_log WHERE topic = ?1 AND k = 'sum')
                       ORDER BY seq DESC LIMIT ?2)) ORDER BY seq"
                };
                let mut q = self.conn.prepare(sql)?;
                let v = q
                    .query_map(params![t, LIST_ASKS as i64], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                v
            };
            let last_sum = rows.iter().rposition(|r| r.0 == "sum");
            // 재검토 요청은 마지막 요약 뒤 최근 LIST_ASKS개만(요약 앞은 요약에 들어 있다 — 15-7). 백업은 전부.
            let asks_after: Vec<usize> = rows
                .iter()
                .enumerate()
                .filter(|(i, r)| r.0 != "room" && r.0 != "sum" && last_sum.is_none_or(|l| *i > l))
                .map(|(i, _)| i)
                .collect();
            let keep_from = asks_after.len().saturating_sub(LIST_ASKS);
            let kept: HashSet<usize> = asks_after[keep_from..].iter().copied().collect();
            let mut log = String::new();
            let mut sums: Vec<(u32, String)> = Vec::new();
            for (i, (k, line, n, md)) in rows.into_iter().enumerate() {
                if backup || k == "room" || k == "sum" || kept.contains(&i) {
                    log.push_str(&line);
                    log.push('\n');
                }
                if let (Some(n), Some(md)) = (n, md) {
                    sums.push((n, md));
                }
            }
            if !log.is_empty() {
                out.push((format!("topic/{t}/log.jsonl"), log));
            }
            if topic_full {
                let keep = if backup {
                    0
                } else {
                    sums.len().saturating_sub(1)
                };
                for (n, md) in sums.into_iter().skip(keep) {
                    out.push((format!("topic/{t}/summary-{n}.md"), format!("{md}\n")));
                }
            }
        }
        for (d, meta) in rooms {
            let reveal = match tok {
                None => true,
                Some(tok) => self.reveal_claims(&d, tok)?,
            };
            out.push((format!("forum/{d}/meta.json"), format!("{meta}\n")));
            let mut posts = String::new();
            let mut sums: Vec<(u32, String)> = Vec::new();
            let mut dec: Option<String> = None;
            let sql = if room_full {
                "SELECT k, line, masked, n, md FROM room_post WHERE room = ?1 ORDER BY seq"
            } else {
                // 목록: 상태 계산에 드는 줄(sum·dec)만
                "SELECT k, line, masked, n, NULL FROM room_post WHERE room = ?1 AND k IN ('sum','dec') ORDER BY seq"
            };
            let mut q = self.conn.prepare(sql)?;
            let rows = q.query_map(params![d], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<u32>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                ))
            })?;
            for row in rows {
                let (k, line, masked, n, md) = row?;
                let l = match masked {
                    Some(mk) if !reveal => mk,
                    _ => line,
                };
                posts.push_str(&l);
                posts.push('\n');
                match (k.as_str(), n, md) {
                    ("sum", Some(n), Some(md)) => sums.push((n, md)),
                    ("dec", _, Some(md)) => dec = Some(md),
                    _ => {}
                }
            }
            if !posts.is_empty() {
                out.push((format!("forum/{d}/posts.jsonl"), posts));
            }
            if room_full {
                let keep = if backup {
                    0
                } else {
                    sums.len().saturating_sub(1)
                };
                for (n, md) in sums.into_iter().skip(keep) {
                    out.push((format!("forum/{d}/sum-{n}.md"), format!("{md}\n")));
                }
                if let Some(md) = dec {
                    out.push((format!("forum/{d}/dec.md"), format!("{md}\n")));
                }
            }
        }
        Ok(out)
    }

    /// 이 토큰에게 이 방의 `prop` 결론 칸을 보여도 되는가: 첫 `obj`를 아직 안 쓴 가림 대상 중
    /// 이 토큰과 같은 계정·같은 역할(그 이름을 쓸 수 있는 토큰)이 없을 때만.
    fn reveal_claims(&self, d: &str, tok: &Tok) -> Result<bool, RelayErr> {
        let Some(rs) = self.room_state(d)? else {
            return Ok(false);
        };
        if rs.blind.is_empty() {
            return Ok(true);
        }
        let objected: HashSet<String> = {
            let mut q = self
                .conn
                .prepare("SELECT DISTINCT fr FROM room_post WHERE room = ?1 AND k = 'obj'")?;
            let v = q
                .query_map(params![d], |r| r.get::<_, String>(0))?
                .collect::<Result<HashSet<_>, _>>()?;
            v
        };
        for b in rs.blind.iter().filter(|b| !objected.contains(*b)) {
            let same_acct = b.starts_with(tok.acct);
            let same_role = self.role_of(b)? == Some(tok.role);
            if same_acct && same_role {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// 재전송 비교용 해시(동작·대상·cid 뺀 본문).
fn op_hash<T: Serialize>(op: &str, target: &str, m: &T) -> String {
    let mut v = serde_json::to_value(m).unwrap_or_default();
    if let Some(o) = v.as_object_mut() {
        o.remove("cid");
    }
    crate::db::token_hash(&format!("{op}\n{target}\n{v}"))
}

fn fop_put(
    conn: &Connection,
    fr: &str,
    cid: &Option<String>,
    h: &str,
    d: &FDone,
) -> Result<(), RelayErr> {
    if let Some(c) = cid {
        conn.execute(
            "INSERT INTO fop(fr, cid, chash, res) VALUES (?1, ?2, ?3, ?4)",
            params![fr, c, h, enc(d)?],
        )?;
    }
    Ok(())
}

/// 방·주제 안 다음 id(`p001`·`l001`) — 줄 수 + 1(git 모드 `next_local`과 같다).
fn next_local(
    conn: &Connection,
    table: &str,
    col: &str,
    idcol: &str,
    key: &str,
    p: char,
) -> Result<String, RelayErr> {
    // 표·칸 이름은 이 파일의 고정 값만 들어온다(사용자 값 아님)
    let n: i64 = conn.query_row(
        &format!("SELECT count({idcol}) FROM {table} WHERE {col} = ?1"),
        params![key],
        |r| r.get(0),
    )?;
    Ok(format!("{p}{:03}", n + 1))
}

/// 이름의 역할(토큰 칸 세기용): 하위 이름 규칙 → 하위, `S-` → 서버, 그 밖 → 지휘.
fn name_role(n: &str) -> Role {
    if rules::is_sub_name(n) {
        Role::Sub
    } else if n.starts_with("S-") {
        Role::Server
    } else {
        Role::Lead
    }
}
