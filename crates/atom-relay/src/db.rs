//! `relay.db` — Relay 원본 저장(설계(docs/concepts.md) 2·4·5절). 엔진·계좌·앱 DB와 다른 파일.
//!
//! - 메시지·첨부·감사는 **추가 전용**(고치기·지우기를 트리거가 막는다). 명부도 덧붙이기만.
//! - 토큰은 **sha256 해시로만** 저장한다(평문 없음). 폐기는 `revoked_ms`를 한 번만 채운다.
//! - 신원: 토큰의 계정·역할(지휘·하위·서버 — E443)과 보낸 이름(`fr`)의 앞머리·역할이 맞아야 한다.

use crate::rules::{self, rerr, Role, RuleErr, MAX_ATT, MAX_REFS, MAX_S, MAX_TO};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::Path;

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
CREATE TABLE IF NOT EXISTS token(
  hash TEXT PRIMARY KEY,
  acct TEXT NOT NULL CHECK (acct GLOB '[A-Z]' AND acct <> 'T'),
  role TEXT NOT NULL CHECK (role IN ('lead','sub','server')),
  label TEXT NOT NULL,
  created_ms INTEGER NOT NULL,
  revoked_ms INTEGER
);
CREATE TABLE IF NOT EXISTS roster(
  name TEXT PRIMARY KEY,
  role TEXT NOT NULL CHECK (role IN ('lead','server')),
  created_ms INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS msg(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  id TEXT NOT NULL UNIQUE,
  ts INTEGER NOT NULL,
  fr TEXT NOT NULL,
  to_list TEXT NOT NULL,
  k TEXT NOT NULL,
  t TEXT NOT NULL,
  re TEXT,
  cid TEXT,
  chash TEXT,
  line TEXT NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS msg_cid ON msg(fr, cid) WHERE cid IS NOT NULL;
CREATE INDEX IF NOT EXISTS msg_t ON msg(t);
CREATE INDEX IF NOT EXISTS msg_ts ON msg(ts);
CREATE INDEX IF NOT EXISTS msg_fr ON msg(fr);
CREATE INDEX IF NOT EXISTS msg_re ON msg(re);
-- 감시 시각(RELAY-WATCH 2단계): 이름별 마지막 장기 폴링(/wait) 시각. 메시지가 아닌 상태라 고쳐 쓴다(앞으로만 — 더 큰 값만)
CREATE TABLE IF NOT EXISTS watch_seen(
  name TEXT PRIMARY KEY,
  ts INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS att(
  id TEXT PRIMARY KEY,
  body TEXT NOT NULL,
  masked INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS audit(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  acct TEXT NOT NULL,
  role TEXT NOT NULL,
  act TEXT NOT NULL,
  ok INTEGER NOT NULL,
  code TEXT NOT NULL,
  ref TEXT
);
CREATE TRIGGER IF NOT EXISTS msg_no_upd BEFORE UPDATE ON msg BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS msg_no_del BEFORE DELETE ON msg BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS att_no_upd BEFORE UPDATE ON att BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS att_no_del BEFORE DELETE ON att BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS audit_no_upd BEFORE UPDATE ON audit BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS audit_no_del BEFORE DELETE ON audit BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS roster_no_upd BEFORE UPDATE ON roster BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS roster_no_del BEFORE DELETE ON roster BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TABLE IF NOT EXISTS backup_run(
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  ts INTEGER NOT NULL,
  ok INTEGER NOT NULL CHECK (ok IN (0, 1)),
  upto INTEGER NOT NULL,
  code TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS restored(
  id TEXT PRIMARY KEY,
  ts INTEGER NOT NULL
);
CREATE TRIGGER IF NOT EXISTS restored_no_upd BEFORE UPDATE ON restored BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS restored_no_del BEFORE DELETE ON restored BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS backup_no_upd BEFORE UPDATE ON backup_run BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS backup_no_del BEFORE DELETE ON backup_run BEGIN SELECT RAISE(ABORT, 'relay: 추가 전용'); END;
CREATE TRIGGER IF NOT EXISTS token_no_del BEFORE DELETE ON token BEGIN SELECT RAISE(ABORT, 'relay: 토큰은 폐기만'); END;
CREATE TRIGGER IF NOT EXISTS token_upd_once BEFORE UPDATE ON token
  WHEN OLD.revoked_ms IS NOT NULL OR NEW.revoked_ms IS NULL OR NEW.hash IS NOT OLD.hash OR NEW.acct IS NOT OLD.acct
    OR NEW.role IS NOT OLD.role OR NEW.label IS NOT OLD.label OR NEW.created_ms IS NOT OLD.created_ms
  BEGIN SELECT RAISE(ABORT, 'relay: 토큰은 폐기만'); END;
"#;

/// 인증된 토큰(평문은 들고 다니지 않는다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tok {
    /// 해시 앞 12자(감사·목록 표시용 — 토큰을 되살릴 수 없다).
    pub short: String,
    pub acct: char,
    pub role: Role,
}

/// `POST /relay/v1/msg` 본문(모르는 칸 거부).
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct NewMsg {
    pub fr: String,
    pub to: Vec<String>,
    pub k: String,
    pub t: String,
    #[serde(default)]
    pub re: Option<String>,
    pub s: String,
    #[serde(default, rename = "ref")]
    pub refs: Vec<String>,
    #[serde(default)]
    pub due: Option<String>,
    #[serde(default)]
    pub u: u8,
    #[serde(default)]
    pub qt: u8,
    /// 첨부 본문(≤64KB 글). 있으면 메시지와 같은 id로 저장하고 `ref`에 `att:<id>`를 더한다.
    #[serde(default)]
    pub att: Option<String>,
    /// 참이면 자동 첨부(도구 `send`의 400바이트 초과·`--summary`): 요약 칸 = `s` + " (전문: relay att <id>)",
    /// 비밀 모양 줄이 있으면 가리지 않고 거부. 거짓이면 `put`처럼 가린다.
    #[serde(default)]
    pub att_note: bool,
    /// 재전송 열쇠(클라이언트가 만든 무작위 값) — 같은 `fr`·`cid`는 한 번만 저장(응답을 잃은 재시도에 중복 없음).
    #[serde(default)]
    pub cid: Option<String>,
}

/// 저장되는 한 줄(git 모드 `msgs/*.jsonl`과 같은 열쇠·순서 — 빈 칸은 쓰지 않는다).
#[derive(Serialize)]
struct Line<'a> {
    id: &'a str,
    ts: i64,
    fr: &'a str,
    to: &'a [String],
    k: &'a str,
    t: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    re: Option<&'a str>,
    s: &'a str,
    #[serde(rename = "ref", skip_serializing_if = "<[String]>::is_empty")]
    refs: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    due: Option<&'a str>,
    #[serde(skip_serializing_if = "is_zero")]
    u: u8,
    #[serde(skip_serializing_if = "is_zero")]
    qt: u8,
}
fn is_zero(v: &u8) -> bool {
    *v == 0
}

/// 쓰기 결과.
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Posted {
    pub id: String,
    /// 같은 `cid`로 이미 저장돼 있어 새로 쓰지 않았다.
    pub dup: bool,
    /// 첨부에서 가린 줄 수.
    pub masked: usize,
}

/// DB 오류(사유 코드 + 값 없는 문구). `status`는 HTTP 상태.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayErr {
    pub status: u16,
    pub code: &'static str,
    pub msg: String,
}
impl RelayErr {
    pub fn new(status: u16, code: &'static str, msg: impl Into<String>) -> Self {
        RelayErr {
            status,
            code,
            msg: msg.into(),
        }
    }
}
impl From<RuleErr> for RelayErr {
    fn from(e: RuleErr) -> Self {
        RelayErr {
            status: 400,
            code: e.code,
            msg: e.msg,
        }
    }
}
impl From<rusqlite::Error> for RelayErr {
    fn from(_: rusqlite::Error) -> Self {
        // DB 오류 원문은 바깥에 내지 않는다(경로·값이 섞일 수 있다)
        RelayErr::new(500, "db", "저장소 오류")
    }
}

/// 재전송 비교용 내용 해시(cid 제외 전 칸).
pub(crate) fn content_hash(m: &NewMsg) -> String {
    let mut c = m.clone();
    c.cid = None;
    token_hash(&serde_json::to_string(&c).unwrap_or_default())
}

/// 토큰 해시(sha256 16진).
pub fn token_hash(token: &str) -> String {
    let d = Sha256::digest(token.as_bytes());
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// KST 날짜(YYYY-MM-DD) — 밀리초에서.
pub fn kst_date(ms: i64) -> String {
    let secs = ms.div_euclid(1000) + 9 * 3600;
    chrono::DateTime::from_timestamp(secs, 0)
        .map(|d| d.format("%Y-%m-%d").to_string())
        .unwrap_or_else(|| "1970-01-01".into())
}

/// KST 날짜의 0시(밀리초) — 토론방·주제 하루 상한용.
pub(crate) fn kst_day_start_pub(ms: i64) -> i64 {
    kst_day_start(ms)
}

/// KST 날짜의 0시(밀리초).
pub(crate) fn kst_day_start(ms: i64) -> i64 {
    let day = (ms + 9 * 3_600_000).div_euclid(86_400_000);
    day * 86_400_000 - 9 * 3_600_000
}

/// 토큰 목록 한 줄: (해시 앞 12자, 계정, 역할, 이름표, 만든 시각, 폐기 시각).
pub type TokenRow = (String, String, String, String, i64, Option<i64>);
/// 감사 한 줄: (계정, 역할, 동작, 결과, 사유 코드, 참조 id).
pub type AuditRow = (String, String, String, bool, String, Option<String>);

/// 이전(RELAY-ACCOUNTS, E509): 옛 `token` 표의 계정 제약 `acct IN ('A','B','C','S')`를 `acct GLOB '[A-Z]' AND acct <> 'T'`로.
/// SQLite는 CHECK를 고치지 못하므로 한 트랜잭션에 새 표로 옮겨 이름을 바꾸고 트리거를 다시 만든다(줄·해시·폐기 시각 그대로).
/// 이미 새 제약이면 아무것도 하지 않는다(멱등).
fn migrate_token_acct(conn: &Connection) -> Result<(), RelayErr> {
    let old = |conn: &Connection| -> Result<bool, RelayErr> {
        let sql: Option<String> = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'token'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(sql.is_some_and(|s| s.contains("IN ('A','B','C','S')")))
    };
    // 빠른 길: 이미 새 제약이면 쓰기 잠금 없이 끝(여러 프로세스가 동시에 열어도 막지 않게)
    if !old(conn)? {
        return Ok(());
    }
    // 감지를 쓰기 잠금 안에서 다시 — 두 프로세스가 동시에 열어도 한쪽만 옮긴다(검토 L2)
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let run = || -> Result<(), RelayErr> {
        if !old(conn)? {
            return Ok(());
        }
        conn.execute_batch(
            r#"
DROP TRIGGER IF EXISTS token_no_del;
DROP TRIGGER IF EXISTS token_upd_once;
CREATE TABLE token_acct_v2(
  hash TEXT PRIMARY KEY,
  acct TEXT NOT NULL CHECK (acct GLOB '[A-Z]' AND acct <> 'T'),
  role TEXT NOT NULL CHECK (role IN ('lead','sub','server')),
  label TEXT NOT NULL,
  created_ms INTEGER NOT NULL,
  revoked_ms INTEGER
);
INSERT INTO token_acct_v2(hash, acct, role, label, created_ms, revoked_ms)
  SELECT hash, acct, role, label, created_ms, revoked_ms FROM token;
DROP TABLE token;
ALTER TABLE token_acct_v2 RENAME TO token;
CREATE TRIGGER token_no_del BEFORE DELETE ON token BEGIN SELECT RAISE(ABORT, 'relay: 토큰은 폐기만'); END;
CREATE TRIGGER token_upd_once BEFORE UPDATE ON token
  WHEN OLD.revoked_ms IS NOT NULL OR NEW.revoked_ms IS NULL OR NEW.hash IS NOT OLD.hash OR NEW.acct IS NOT OLD.acct
    OR NEW.role IS NOT OLD.role OR NEW.label IS NOT OLD.label OR NEW.created_ms IS NOT OLD.created_ms
  BEGIN SELECT RAISE(ABORT, 'relay: 토큰은 폐기만'); END;
"#,
        )?;
        Ok(())
    };
    match run() {
        Ok(()) => conn.execute_batch("COMMIT").map_err(|e| {
            let _ = conn.execute_batch("ROLLBACK");
            RelayErr::from(e)
        }),
        Err(e) => {
            let _ = conn.execute_batch("ROLLBACK");
            Err(e)
        }
    }
}

pub struct RelayDb {
    pub(crate) conn: Connection,
}

impl RelayDb {
    pub fn open(path: &Path) -> Result<Self, RelayErr> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(SCHEMA)?;
        // 이전: AB3a 검토 전 파일에는 msg.chash가 없다(CREATE IF NOT EXISTS는 칸을 더하지 않음)
        let has_chash: bool = conn
            .prepare("SELECT 1 FROM pragma_table_info('msg') WHERE name = 'chash'")?
            .exists([])?;
        if !has_chash {
            conn.execute_batch("ALTER TABLE msg ADD COLUMN chash TEXT")?;
        }
        conn.execute_batch(crate::forum::SCHEMA)?;
        migrate_token_acct(&conn)?;
        Ok(RelayDb { conn })
    }

    // ---------- 토큰·명부(사람이 CLI로) ----------

    /// 새 토큰 — 평문은 돌려주기만 하고 저장하지 않는다(해시만).
    pub fn token_new(
        &self,
        acct: char,
        role: Role,
        label: &str,
        now: i64,
    ) -> Result<(String, String), RelayErr> {
        if !rules::acct_ok(acct) {
            return Err(RelayErr::new(
                400,
                "bad_acct",
                "계정은 대문자 한 글자(T 제외)",
            ));
        }
        if (acct == rules::SERVER_ACCT) != (role == Role::Server) {
            return Err(RelayErr::new(
                400,
                "bad_role",
                "서버 토큰은 계정 S, 계정 S는 서버 토큰만",
            ));
        }
        // 유효한 계정은 명부 기준(RELAY-ACCOUNTS): 그 계정의 지휘(서버는 `S-…`)를 명부에 먼저 넣는다
        if !self.acct_active(acct)? {
            return Err(RelayErr::new(
                400,
                "acct_not_in_roster",
                "명부에 그 계정의 지휘(서버는 S-…)가 없다 — roster add 먼저",
            ));
        }
        if label.is_empty()
            || label.len() > 40
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(RelayErr::new(400, "bad_label", "이름표는 영숫자·- 40자 안"));
        }
        let mut raw = [0u8; 32];
        getrandom::getrandom(&mut raw)
            .map_err(|_| RelayErr::new(500, "rng", "난수를 만들 수 없다"))?;
        let token = format!(
            "rly_{}",
            raw.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let h = token_hash(&token);
        self.conn.execute(
            "INSERT INTO token(hash, acct, role, label, created_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![h, acct.to_string(), role.as_str(), label, now],
        )?;
        self.audit(
            now,
            &acct.to_string(),
            role.as_str(),
            "token_new",
            true,
            "ok",
            Some(&h[..12]),
        )?;
        Ok((token, h[..12].to_string()))
    }

    /// 토큰 폐기(해시 앞 12자로).
    pub fn token_revoke(&self, short: &str, now: i64) -> Result<(), RelayErr> {
        if short.len() != 12 || !short.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(RelayErr::new(400, "bad_id", "토큰 id는 해시 앞 12자(16진)"));
        }
        let n = self.conn.execute(
            "UPDATE token SET revoked_ms = ?1 WHERE substr(hash, 1, 12) = ?2 AND revoked_ms IS NULL",
            params![now, short],
        )?;
        if n != 1 {
            return Err(RelayErr::new(404, "not_found", "살아 있는 토큰이 없다"));
        }
        self.audit(now, "-", "-", "token_revoke", true, "ok", Some(short))?;
        Ok(())
    }

    /// 토큰 목록(해시 앞 12자·계정·역할·이름표·만든 시각·폐기 시각).
    pub fn token_list(&self) -> Result<Vec<TokenRow>, RelayErr> {
        let mut st = self.conn.prepare(
            "SELECT substr(hash, 1, 12), acct, role, label, created_ms, revoked_ms FROM token ORDER BY created_ms",
        )?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 평문 토큰 → 살아 있는 토큰이면 신원.
    pub fn auth(&self, token: &str) -> Result<Option<Tok>, RelayErr> {
        if token.len() > 200 {
            return Ok(None);
        }
        let h = token_hash(token);
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT acct, role FROM token WHERE hash = ?1 AND revoked_ms IS NULL",
                params![h],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(row.and_then(|(a, r)| {
            Some(Tok {
                short: h[..12].to_string(),
                acct: a.chars().next()?,
                role: Role::parse(&r)?,
            })
        }))
    }

    /// 명부 추가(지휘·서버 이름 — 하위는 이름 규칙으로).
    pub fn roster_add(&self, name: &str, role: Role, now: i64) -> Result<(), RelayErr> {
        // `<계정>-c-`로 시작하는 이름은 하위 모양이라 명부(지휘·서버)에 넣지 않는다(하위 칸 셈을 속이지 못하게 — AB3b 재검토 L-c)
        if !rules::name_ok(name) || rules::is_sub_name(name) || name.get(1..4) == Some("-c-") {
            return Err(RelayErr::new(
                400,
                "bad_name",
                "지휘·서버 이름 형식이 아니다(하위 이름은 명부에 넣지 않는다)",
            ));
        }
        let ok = match role {
            Role::Lead => !name.starts_with("S-"),
            Role::Server => name.starts_with("S-"),
            Role::Sub => false,
        };
        if !ok {
            return Err(RelayErr::new(
                400,
                "bad_role",
                "지휘는 S- 밖의 계정, 서버는 S-",
            ));
        }
        self.conn
            .execute(
                "INSERT INTO roster(name, role, created_ms) VALUES (?1, ?2, ?3)",
                params![name, role.as_str(), now],
            )
            .map_err(|_| RelayErr::new(409, "exists", "이미 명부에 있다"))?;
        self.audit(
            now,
            &name[..1],
            role.as_str(),
            "roster_add",
            true,
            "ok",
            Some(name),
        )?;
        Ok(())
    }

    pub fn roster_list(&self) -> Result<Vec<(String, String)>, RelayErr> {
        let mut st = self
            .conn
            .prepare("SELECT name, role FROM roster ORDER BY name")?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 계정이 살아 있는가 = 명부에 그 계정 글자로 시작하는 지휘·서버 이름이 하나라도 있다(RELAY-ACCOUNTS — 유효한 계정은
    /// 박아 둔 목록이 아니라 명부 기준). 명부가 없는 계정의 하위 이름(`Q-c-…`)·계정 전체(`Q-*`)·토큰은 받지 않는다.
    pub fn acct_active(&self, acct: char) -> Result<bool, RelayErr> {
        if !rules::acct_ok(acct) {
            return Ok(false);
        }
        Ok(self
            .conn
            .prepare("SELECT 1 FROM roster WHERE substr(name, 1, 2) = ?1 LIMIT 1")?
            .exists(params![format!("{acct}-")])?)
    }

    /// 명부에 있는 이름인가(지휘·서버 — 하위는 명부에 없다).
    pub fn roster_has(&self, name: &str) -> Result<bool, RelayErr> {
        Ok(self
            .conn
            .prepare("SELECT 1 FROM roster WHERE name = ?1")?
            .exists(params![name])?)
    }

    /// 이름의 역할: 명부 → 없으면 하위 이름 규칙(그 계정이 명부에 있을 때만).
    pub fn role_of(&self, name: &str) -> Result<Option<Role>, RelayErr> {
        let r: Option<String> = self
            .conn
            .query_row(
                "SELECT role FROM roster WHERE name = ?1",
                params![name],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(r) = r {
            return Ok(Role::parse(&r));
        }
        let acct = name.chars().next().unwrap_or('-');
        Ok(if rules::is_sub_name(name) && self.acct_active(acct)? {
            Some(Role::Sub)
        } else {
            None
        })
    }

    /// 이 토큰이 이 이름으로 쓰고 읽을 수 있는가 — 계정 앞머리(교차 사칭 막음)·역할(같은 계정 안 지휘/하위 — E443).
    pub fn authorize_name(&self, tok: &Tok, name: &str) -> Result<Role, RelayErr> {
        if !rules::name_ok(name) {
            return Err(RelayErr::new(
                400,
                "bad_name",
                "이름 형식이 아니다(예 A-main·C-c-x8b)",
            ));
        }
        if !name.starts_with(tok.acct) {
            return Err(RelayErr::new(
                403,
                "acct_mismatch",
                "토큰의 계정과 이름 앞머리가 다르다(다른 계정 이름으로 쓸 수 없다)",
            ));
        }
        let role = self.role_of(name)?.ok_or_else(|| {
            RelayErr::new(
                400,
                "not_in_roster",
                "명부에 없는 이름(지휘·서버는 명부, 하위는 <계정>-c-<짧은 이름>)",
            )
        })?;
        if role != tok.role {
            return Err(RelayErr::new(
                403,
                "role_mismatch",
                format!(
                    "{} 토큰으로 {} 이름을 쓸 수 없다(지휘·하위 토큰 2종 — E443)",
                    tok.role.as_str(),
                    role.as_str()
                ),
            ));
        }
        Ok(role)
    }

    // ---------- 감사 ----------

    /// 감사 한 줄(토큰 평문·본문은 넣지 않는다 — 계정·역할·동작·결과·사유 코드·id만).
    #[allow(clippy::too_many_arguments)]
    pub fn audit(
        &self,
        now: i64,
        acct: &str,
        role: &str,
        act: &str,
        ok: bool,
        code: &str,
        r: Option<&str>,
    ) -> Result<(), RelayErr> {
        self.conn.execute(
            "INSERT INTO audit(ts, acct, role, act, ok, code, ref) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![now, acct, role, act, ok as i64, code, r],
        )?;
        Ok(())
    }

    /// 감사 줄 (계정, 역할, 동작, 결과, 코드, 참조) — 시험·관리자 API(다음 단계)용.
    pub fn audit_rows(&self) -> Result<Vec<AuditRow>, RelayErr> {
        let mut st = self
            .conn
            .prepare("SELECT acct, role, act, ok, code, ref FROM audit ORDER BY seq")?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get::<_, i64>(3)? != 0,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ---------- 메시지 ----------

    fn find_row(&self, id: &str) -> Result<Option<(String, String, String)>, RelayErr> {
        Ok(self
            .conn
            .query_row(
                "SELECT fr, to_list, line FROM msg WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?)
    }

    /// 한 줄(`GET /msg/:id`).
    pub fn get_line(&self, id: &str) -> Result<Option<String>, RelayErr> {
        Ok(self.find_row(id)?.map(|r| r.2))
    }

    /// 첨부 본문.
    pub fn get_att(&self, id: &str) -> Result<Option<String>, RelayErr> {
        Ok(self
            .conn
            .query_row("SELECT body FROM att WHERE id = ?1", params![id], |r| {
                r.get(0)
            })
            .optional()?)
    }

    /// 보내기(검사 → id 매김 → 추가). 신원·권한·크기·비밀·답 대상을 모두 여기서 강제한다.
    pub fn post(&mut self, tok: &Tok, m: &NewMsg, now: i64) -> Result<Posted, RelayErr> {
        let c = match self.check_msg(tok, m)? {
            Checked::Dup(p) => return Ok(p),
            c => c,
        };
        let tx = self.conn.transaction()?;
        let p = insert_msg(&tx, m, c, now)?;
        tx.commit()?;
        Ok(p)
    }

    /// 메시지 검사(쓰기 전 전부) — 토론방 초대·차례 알림(note)도 같은 검사를 거친다(AB3b).
    pub(crate) fn check_msg(&self, tok: &Tok, m: &NewMsg) -> Result<Checked, RelayErr> {
        let role = self.authorize_name(tok, &m.fr)?;
        if let Some(c) = &m.cid {
            if !rules::cid_ok(c) {
                return Err(RelayErr::new(400, "bad_cid", "cid 형식(영숫자·- 8~64자)"));
            }
            let prev: Option<(String, Option<String>)> = self
                .conn
                .query_row(
                    "SELECT id, chash FROM msg WHERE fr = ?1 AND cid = ?2",
                    params![m.fr, c],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            if let Some((id, chash)) = prev {
                // 같은 cid에 다른 내용이면 조용히 옛 id를 주지 않고 거부(새 글이 사라진 줄 모르게 — 검토 L2)
                if chash.as_deref() != Some(content_hash(m).as_str()) {
                    return Err(RelayErr::new(
                        409,
                        "cid_conflict",
                        "같은 cid로 다른 내용 — 새 cid로 보낸다",
                    ));
                }
                return Ok(Checked::Dup(Posted {
                    id,
                    dup: true,
                    masked: 0,
                }));
            }
        }
        if !rules::KINDS.contains(&m.k.as_str()) {
            return Err(RelayErr::new(400, "bad_kind", "모르는 종류"));
        }
        if !rules::may(role, &m.k) {
            return Err(RelayErr::new(
                403,
                "kind_forbidden",
                format!(
                    "{}는 '{}'를 보낼 수 없다(설계 3절 권한표)",
                    role.as_str(),
                    m.k
                ),
            ));
        }
        self.check_to(role, tok.acct, &m.to)?;
        if !rules::t_ok(&m.t) {
            return Err(rerr(
                "bad_t",
                "주제(t) 형식: 작업·결정 ID(영숫자·.-_ 64자 안), 비밀 모양 금지",
            )
            .into());
        }
        if m.u > 1 || m.qt > 1 {
            return Err(RelayErr::new(400, "bad_flag", "u·qt는 0 또는 1"));
        }
        let is_answer = rules::is_answer(&m.k, m.re.is_some());
        if m.att_note {
            rules::check_text("요약", &m.s, MAX_S, false)?;
            if m.s.contains('\n') || m.s.trim().is_empty() {
                return Err(RelayErr::new(
                    400,
                    "bad_summary",
                    "요약은 한 줄(비면 안 됨)",
                ));
            }
        } else {
            rules::check_text("요약", &m.s, MAX_S, m.k == "ack")?;
        }
        if m.k == "user" && !rules::has_date(&m.s) {
            return Err(RelayErr::new(
                400,
                "user_date",
                "사용자 지시 전달(user)은 원문 날짜(YYYY-MM-DD)가 있어야 한다(설계 3절 2)",
            ));
        }
        if matches!(m.k.as_str(), "ack" | "ans" | "done") && m.re.is_none() {
            return Err(RelayErr::new(
                400,
                "need_re",
                "답(ack·ans·done)은 답할 메시지(re)가 있어야 한다",
            ));
        }
        let room = if m.att.is_some() {
            MAX_REFS - 1
        } else {
            MAX_REFS
        };
        if m.refs.len() > room {
            return Err(RelayErr::new(
                400,
                "bad_ref",
                format!("ref: {room}개 넘음(첨부가 1칸을 쓴다)"),
            ));
        }
        for r in &m.refs {
            rules::check_ref(r)?;
            if r.starts_with("att:") {
                // 첨부 위치는 서버가 붙인다(남의 첨부를 단 것처럼 꾸미지 못하게 — 검토 L5)
                return Err(RelayErr::new(
                    400,
                    "bad_ref",
                    "ref: att:는 서버가 붙인다(첨부는 att 칸으로)",
                ));
            }
        }
        if let Some(d) = &m.due {
            if !rules::date_ok(d) {
                return Err(RelayErr::new(400, "bad_due", "기한(due)은 YYYY-MM-DD"));
            }
        }
        if let Some(re) = &m.re {
            if !rules::id_ok(re) {
                return Err(RelayErr::new(400, "bad_re", "re 형식이 아니다"));
            }
            let (ofr, oto, _) = self
                .find_row(re)?
                .ok_or_else(|| RelayErr::new(404, "re_missing", "답할 메시지가 없다"))?;
            if is_answer {
                if ofr == m.fr {
                    return Err(RelayErr::new(403, "own_msg", "자기 글에는 답하지 않는다"));
                }
                if !is_recipient(&m.fr, role, &oto) {
                    return Err(RelayErr::new(
                        403,
                        "not_recipient",
                        "내가 받는 쪽이 아닌 메시지에는 답하지 않는다(남의 요청을 닫지 않게)",
                    ));
                }
            }
        }
        let (att_body, masked) = match &m.att {
            None => (None, 0),
            Some(a) => {
                if a.len() > MAX_ATT {
                    return Err(RelayErr::new(
                        413,
                        "att_too_long",
                        format!("첨부 {}바이트 > 상한 {MAX_ATT}바이트", a.len()),
                    ));
                }
                if a.contains('\0') {
                    return Err(RelayErr::new(400, "att_binary", "첨부는 글만"));
                }
                if a.is_empty() {
                    return Err(RelayErr::new(400, "empty", "첨부: 비어 있다"));
                }
                if m.att_note {
                    // 자동 첨부는 도구 send_att와 같게 전문 전체도 검사(줄을 나눠 비밀을 숨기지 못하게 — 검토 M2)
                    // CRLF 본문은 받는다(CR만 지우고 검사 — 저장 본문도 가림 단계에서 CR이 빠진다)
                    rules::check_text("본문(자동 첨부)", &a.replace('\r', ""), MAX_ATT, false)?;
                } else if role == Role::Sub {
                    // 가림 첨부(put)는 서버·지휘만(설계 6-1 — 검토 L4)
                    return Err(RelayErr::new(
                        403,
                        "put_forbidden",
                        "가림 첨부(put)는 서버·지휘만 — 하위는 자동 첨부(요약 + 전문)로",
                    ));
                }
                let (body, masked, _) = rules::mask_attachment(a);
                if body.len() > MAX_ATT {
                    return Err(RelayErr::new(
                        413,
                        "att_too_long",
                        format!("첨부가 가린 뒤 {}바이트 > 상한 {MAX_ATT}바이트", body.len()),
                    ));
                }
                if m.att_note && masked > 0 {
                    return Err(RelayErr::new(
                        400,
                        "secret",
                        format!("본문(자동 첨부): 비밀·개인정보 모양 줄 {masked}개 — 비밀은 채널에 넣지 않는다(설계 12·16절)"),
                    ));
                }
                (Some(body), masked)
            }
        };
        Ok(Checked::New { att_body, masked })
    }

    fn check_to(&self, role: Role, acct: char, to: &[String]) -> Result<(), RelayErr> {
        if to.is_empty() {
            return Err(RelayErr::new(400, "bad_to", "받는 쪽이 없다"));
        }
        if to.len() > MAX_TO {
            return Err(RelayErr::new(400, "bad_to", "받는 쪽 16명 넘음"));
        }
        for x in to {
            match x.as_str() {
                "*" => {
                    if role != Role::Lead {
                        return Err(RelayErr::new(
                            403,
                            "broadcast_forbidden",
                            "전체 공지(*)는 지휘만 보낸다(설계 3절)",
                        ));
                    }
                }
                x if rules::acct_broadcast(x).is_some() => {
                    // 명부에 없는 계정 전체는 받는 쪽이 아니다(유효한 계정은 명부 기준)
                    if !self.acct_active(x.chars().next().unwrap_or('-'))? {
                        return Err(RelayErr::new(
                            400,
                            "bad_to",
                            "받는 쪽: 명부에 없는 계정 전체(<계정>-*)",
                        ));
                    }
                    // 계정 지휘 전체: 지휘가 아니면(하위·서버) 자기 계정만(`<계정>-*`를 모아 * 를 흉내 내지 못하게 — 검토 M3)
                    if role != Role::Lead && !x.starts_with(acct) {
                        return Err(RelayErr::new(
                            403,
                            "broadcast_forbidden",
                            "하위는 다른 계정 지휘 전체(<계정>-*)에 보내지 못한다 — 이름으로 보낸다(설계 3절)",
                        ));
                    }
                }
                n => {
                    if !rules::name_ok(n) || self.role_of(n)?.is_none() {
                        return Err(RelayErr::new(
                            400,
                            "bad_to",
                            "받는 쪽: 명부에 없는 이름·형식",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// 수신함: 나에게 와서 내가 아직 답(ack·ans·done·block·서버의 `out --re`)하지 않은 것(내 글·ack 줄 제외), `days`일 창, 오래된 것부터.
    pub fn inbox(&self, tok: &Tok, me: &str, days: i64, now: i64) -> Result<Vec<String>, RelayErr> {
        let role = self.authorize_name(tok, me)?;
        let from = kst_day_start(now - days.clamp(1, 60) * 86_400_000);
        let answered: HashSet<String> = {
            let mut st = self.conn.prepare(
                "SELECT re FROM msg WHERE fr = ?1 AND re IS NOT NULL AND k IN ('ack','ans','done','block','out')",
            )?;
            let v = st
                .query_map(params![me], |r| r.get::<_, String>(0))?
                .collect::<Result<HashSet<_>, _>>()?;
            v
        };
        let mut st = self.conn.prepare(
            "SELECT id, fr, to_list, k, line FROM msg WHERE ts >= ?1 AND fr <> ?2 AND k <> 'ack' ORDER BY ts, seq",
        )?;
        let mut out = Vec::new();
        let rows = st.query_map(params![from, me], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            let (id, to, line) = row?;
            if answered.contains(&id) || !is_recipient(me, role, &to) {
                continue;
            }
            out.push(line);
            if out.len() >= 1000 {
                break;
            }
        }
        Ok(out)
    }

    /// 주제 스레드(시간순, 2,000줄까지).
    pub fn thread(&self, t: &str) -> Result<Vec<String>, RelayErr> {
        if !rules::t_ok(t) {
            return Err(RelayErr::new(400, "bad_t", "주제 형식이 아니다"));
        }
        let mut st = self
            .conn
            .prepare("SELECT line FROM msg WHERE t = ?1 ORDER BY ts, seq LIMIT 2000")?;
        let v = st
            .query_map(params![t], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(v)
    }

    /// 작업 ID 줄(RELAY-WATCH ⑦, 도구 `relay thread --id`와 같은 판정): 주제(`t`)가 그 ID이거나 `ref`에 `w:<ID>`가 있는 줄
    /// 그리고 그 줄들에 답한(`re`) 줄(답의 답까지). 시간순, `WORK_MAX`줄까지(넘으면 오래된 쪽부터 자른다 — 최근이 중요).
    /// 시작 줄은 최근 `WORK_WINDOW`줄 안에서만 찾는다(전역 잠금 안의 글자 훑기 비용 상한 — 검토 L1, 분당 상한은 api).
    pub fn work(&self, w: &str) -> Result<Vec<String>, RelayErr> {
        if !rules::wid_ok(w) {
            return Err(RelayErr::new(400, "bad_wid", "작업 ID 형식이 아니다"));
        }
        let tag = format!("w:{w}");
        // (seq, id, line) — 후보는 주제 일치 + 줄에 "w:<ID>" 글자가 있는 것, ref 칸을 풀어 다시 확인한다(요약 글자로 잡히지 않게)
        let mut got: std::collections::BTreeMap<i64, String> = std::collections::BTreeMap::new();
        let mut ids: Vec<String> = Vec::new();
        let mut inset: HashSet<String> = HashSet::new();
        {
            let mut st = self.conn.prepare(
                "SELECT seq, id, t, line FROM msg WHERE seq > (SELECT COALESCE(MAX(seq), 0) FROM msg) - ?3
                   AND (t = ?1 OR instr(line, ?2) > 0) ORDER BY seq",
            )?;
            let quoted = format!("\"{tag}\"");
            let rows = st.query_map(params![w, quoted, WORK_WINDOW], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            })?;
            for row in rows {
                let (seq, id, t, line) = row?;
                let hit = t == w || line_refs(&line).iter().any(|r| r == &tag);
                if hit && inset.insert(id.clone()) {
                    ids.push(id);
                    got.insert(seq, line);
                }
            }
        }
        // 답 사슬(너비 우선 — 한 번에 하나의 id, re 색인을 탄다). 상한을 넘으면 멈춘다
        let mut st = self
            .conn
            .prepare("SELECT seq, id, line FROM msg WHERE re = ?1 ORDER BY seq")?;
        let mut i = 0;
        while i < ids.len() && got.len() < WORK_SCAN_MAX {
            let parent = ids[i].clone();
            i += 1;
            let rows = st.query_map(params![parent], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in rows {
                let (seq, id, line) = row?;
                if inset.insert(id.clone()) {
                    ids.push(id);
                    got.insert(seq, line);
                }
            }
        }
        // 시간순(ts, seq) — 저장 순번은 restore 때 ts와 어긋날 수 있어 줄의 ts로 다시 정렬
        let mut v: Vec<(i64, i64, String)> = got
            .into_iter()
            .map(|(seq, line)| (line_ts(&line), seq, line))
            .collect();
        v.sort();
        let skip = v.len().saturating_sub(WORK_MAX);
        Ok(v.into_iter().skip(skip).map(|(_, _, l)| l).collect())
    }

    /// 기간의 줄(KST 날짜 `from`~`to`, 양끝 포함, 최근 5,000줄까지) — `open`·`digest`용.
    pub fn lines(&self, from: Option<&str>, to: Option<&str>) -> Result<Vec<String>, RelayErr> {
        let f = match from {
            Some(d) => day_ms(d)?,
            None => i64::MIN,
        };
        let t = match to {
            Some(d) => day_ms(d)? + 86_400_000,
            None => i64::MAX,
        };
        // 최근 5,000줄(시간순으로 돌려준다)
        let mut st = self.conn.prepare(
            "SELECT line FROM (SELECT line, ts, seq FROM msg WHERE ts >= ?1 AND ts < ?2 ORDER BY ts DESC, seq DESC LIMIT 5000) ORDER BY ts, seq",
        )?;
        let v = st
            .query_map(params![f, t], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(v)
    }
}

/// 검사 결과: 같은 `cid`로 이미 있음 / 새로 쓸 것(가린 첨부 본문·가린 줄 수).
pub(crate) enum Checked {
    Dup(Posted),
    New {
        att_body: Option<String>,
        masked: usize,
    },
}

/// 검사를 마친 메시지를 쓴다(id 매김 → 추가) — 부르는 쪽이 트랜잭션을 연다(토론방 쓰기와 한 트랜잭션에 묶기 위해).
pub(crate) fn insert_msg(
    conn: &Connection,
    m: &NewMsg,
    c: Checked,
    now: i64,
) -> Result<Posted, RelayErr> {
    let (att_body, masked) = match c {
        Checked::Dup(p) => return Ok(p),
        Checked::New { att_body, masked } => (att_body, masked),
    };
    let date = kst_date(now);
    let dd: String = date.chars().filter(|c| *c != '-').collect();
    let prefix = format!("{}-{}-", m.fr, dd);
    let last: Option<String> = conn
        .query_row(
            // restore로 들어온 git 모드 줄(`…-NNNN-g`)은 순번에서 뺀다(서버 id와 겹치지 않게 — AB3a-3)
            "SELECT id FROM msg WHERE fr = ?1 AND substr(id, 1, ?2) = ?3 AND length(id) = ?2 + 4 ORDER BY id DESC LIMIT 1",
            params![m.fr, prefix.len() as i64, prefix],
            |r| r.get(0),
        )
        .optional()?;
    let seq = last
        .and_then(|l| l[prefix.len()..].parse::<u32>().ok())
        .unwrap_or(0)
        + 1;
    if seq > 9999 {
        return Err(RelayErr::new(
            429,
            "day_cap",
            "한 이름의 하루 상한(9,999줄)을 넘었다",
        ));
    }
    let id = format!("{prefix}{seq:04}");
    let mut refs = m.refs.clone();
    let s = if att_body.is_some() {
        refs.push(format!("att:{id}"));
        if m.att_note {
            format!("{} (전문: relay att {id})", m.s)
        } else {
            m.s.clone()
        }
    } else {
        m.s.clone()
    };
    if s.len() > MAX_S {
        return Err(RelayErr::new(
            400,
            "too_long",
            format!(
                "요약 {}바이트 > 상한 {MAX_S}바이트(자동 첨부 안내가 칸을 쓴다)",
                s.len()
            ),
        ));
    }
    let line = serde_json::to_string(&Line {
        id: &id,
        ts: now,
        fr: &m.fr,
        to: &m.to,
        k: &m.k,
        t: &m.t,
        re: m.re.as_deref(),
        s: &s,
        refs: &refs,
        due: m.due.as_deref(),
        u: m.u,
        qt: m.qt,
    })
    .map_err(|_| RelayErr::new(500, "encode", "줄을 만들 수 없다"))?;
    conn.execute(
            "INSERT INTO msg(id, ts, fr, to_list, k, t, re, cid, chash, line) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![id, now, m.fr, m.to.join(","), m.k, m.t, m.re, m.cid, m.cid.as_ref().map(|_| content_hash(m)), line],
        )?;
    if let Some(b) = &att_body {
        conn.execute(
            "INSERT INTO att(id, body, masked) VALUES (?1, ?2, ?3)",
            params![id, b, masked as i64],
        )?;
    }
    Ok(Posted {
        id,
        dup: false,
        masked,
    })
}

/// KST 날짜 → 그날 0시(밀리초).
fn day_ms(d: &str) -> Result<i64, RelayErr> {
    if !rules::date_ok(d) {
        return Err(RelayErr::new(400, "bad_date", "날짜는 YYYY-MM-DD"));
    }
    let nd = chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
        .map_err(|_| RelayErr::new(400, "bad_date", "날짜가 아니다"))?;
    let utc = nd
        .and_hms_opt(0, 0, 0)
        .map(|x| x.and_utc().timestamp_millis())
        .unwrap_or(0);
    Ok(utc - 9 * 3_600_000)
}

/// `relay/v1/work` 응답 상한(줄).
pub const WORK_MAX: usize = 2_000;
/// 작업 ID 시작 줄을 찾는 범위(최근 줄 수 — `/lines` 5,000줄보다 넓고, 한 번 훑기의 비용은 묶인다).
const WORK_WINDOW: i64 = 50_000;
/// 작업 ID 답 사슬을 훑는 상한(줄 — 전역 잠금을 오래 쥐지 않게).
const WORK_SCAN_MAX: usize = 5_000;

/// 저장된 줄의 `ref` 칸(없거나 못 읽으면 빈 목록).
fn line_refs(line: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| v.get("ref").cloned())
        .and_then(|r| serde_json::from_value::<Vec<String>>(r).ok())
        .unwrap_or_default()
}
/// 저장된 줄의 `ts`(못 읽으면 0).
fn line_ts(line: &str) -> i64 {
    serde_json::from_str::<serde_json::Value>(line)
        .ok()
        .and_then(|v| v.get("ts").and_then(|t| t.as_i64()))
        .unwrap_or(0)
}

/// 받는 쪽 목록에 내가 있는가(이름, 지휘면 `*`·`<계정>-*`).
pub(crate) fn is_recipient(me: &str, role: Role, to: &str) -> bool {
    to.split(',').any(|x| {
        x == me
            || (role == Role::Lead
                && (x == "*" || (x.len() == 3 && x.ends_with("-*") && me.starts_with(&x[..1]))))
    })
}
