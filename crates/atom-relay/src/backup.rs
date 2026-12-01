//! GitHub 백업 — 내보내기·상태(설계(docs/concepts.md), AB3a-3).
//!
//! `atom-relay`는 프로세스를 띄우지 않는다(`tests/isolation.rs`, 18-8 S4) — 그래서 일을 둘로 나눈다:
//! - **이 모듈(서버 실행 파일 안):** `relay.db`의 새 줄·첨부를 백업 저장소 **작업 사본 폴더**에 git 모드와 같은 꼴
//!   (`msgs/<KST 날짜>/<계정>.jsonl` 끝에 덧붙임 · `att/<id>.txt` 새 파일)로 쓴다. 이미 있는 id는 쓰지 않는다
//!   (id로 중복 제거 — 같은 브랜치에 git 모드 줄이 섞여도, push 실패 뒤 다시 내보내도 두 번 쓰지 않는다).
//!   기존 줄은 고치지 않는다(추가 전용).
//! - **`tools/relay/relay-backup`(셸, 수집 작업처럼 1분마다):** 받기 → 내보내기 → 커밋 → 강제 아닌 push →
//!   `atom-relay backup mark`로 결과(성공·실패)를 `backup_run`에 한 줄.
//!
//! 상태(`backup_run`, 추가 전용): 관리자 API(`backup{last_ok_ts,lag_s,failing}`)가 같은 계산으로 읽는다 — `backup_status`.

use crate::db::{kst_date, RelayDb, RelayErr};
use crate::sig::{SigKey, SigLine};
use rusqlite::params;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// 한 번에 내보내는 최대 줄 수(밀린 줄은 다음 회차 — 지연 `lag_s`에 보인다).
pub const EXPORT_BATCH: i64 = 20_000;
/// 백업 파일 하나의 읽기 상한(이보다 크면 내보내기 실패 — 이상 파일).
pub const MAX_FILE: u64 = 256 * 1024 * 1024;
/// 다리가 읽는 파일 하나의 상한(컨테이너 메모리 한도 256m — 넘으면 실패해 경보, RELAY-BRIDGE M2).
pub const BRIDGE_MAX_FILE: u64 = 8 * 1024 * 1024;

/// 관리자 화면이 보는 백업 상태(설계 9절 ① "백업 지연").
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupStatus {
    /// 마지막 성공 시각(밀리초). 성공이 한 번도 없으면 없음.
    pub last_ok_ts: Option<i64>,
    /// 아직 백업되지 않은 가장 오래된 줄이 기다린 초(밀린 줄이 없으면 0).
    pub lag_s: i64,
    /// 마지막 회차가 실패했다.
    pub failing: bool,
}

/// 내보내기 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportReport {
    /// 다리: 사본에 같은 id의 다른 줄·첨부가 먼저 있어 건너뛴 서버 줄(변조 의심 — 경보).
    pub conflicts: usize,
    /// 이번 회차가 포함한 `msg.seq` 최대(성공 표시 `mark --ok`에 넘긴다). 새 줄이 없으면 지난 성공 값.
    pub upto: i64,
    /// 새로 쓴 줄(이미 있던 id는 세지 않음).
    pub lines: usize,
    /// 새로 쓴 첨부.
    pub atts: usize,
    /// 이미 있어 건너뛴 줄.
    pub skipped: usize,
    /// 새로 쓴 서명(키를 준 회차만).
    pub sigs: usize,
}

/// 내보낼 줄 하나(첨부 본문은 따로 읽는다 — RELAY-BK-MEM).
struct Row {
    seq: i64,
    id: String,
    ts: i64,
    fr: String,
    line: String,
    has_att: bool,
    restored: bool,
}

/// 서명 곁 파일의 id → 줄(형식이 틀린 줄은 실패 — 서명 파일은 이 실행 파일만 쓴다).
fn existing_sigs(path: &Path) -> Result<(HashMap<String, SigLine>, bool), RelayErr> {
    let Ok(f) = std::fs::File::open(path) else {
        return Ok((HashMap::new(), true));
    };
    let meta = f
        .metadata()
        .map_err(|_| e_export("서명 파일을 읽을 수 없다"))?;
    if meta.len() > MAX_FILE {
        return Err(e_export("서명 파일이 너무 크다"));
    }
    let mut s = String::new();
    f.take(MAX_FILE)
        .read_to_string(&mut s)
        .map_err(|_| e_export("서명 파일이 UTF-8이 아니다"))?;
    let mut ids = HashMap::new();
    for l in s.lines().filter(|l| !l.is_empty()) {
        let v: SigLine = serde_json::from_str(l).map_err(|_| {
            RelayErr::new(
                409,
                "conflict",
                "서명 파일에 형식이 틀린 줄(변조 의심 — 고치지 않는다)",
            )
        })?;
        ids.entry(v.id.clone()).or_insert(v);
    }
    Ok((ids, s.is_empty() || s.ends_with('\n')))
}

/// 한 (날짜·계정)의 서버 줄 서명을 곁 파일에 덧붙인다. 같은 키의 다른 서명이 이미 있으면 멈춘다(변조 의심),
/// 다른 키의 서명이 있으면 그대로 둔다(키를 바꾼 뒤 — restore는 그 줄을 서명 없음으로 본다).
fn write_sigs(
    dir: &Path,
    date: &str,
    acct: &str,
    rs: &[&Row],
    k: &SigKey,
    att_of: &mut dyn FnMut(&str) -> Result<String, RelayErr>,
) -> Result<usize, RelayErr> {
    let todo: Vec<&&Row> = rs
        .iter()
        .filter(|r| !r.id.ends_with("-g") && !r.restored)
        .collect();
    if todo.is_empty() {
        return Ok(0);
    }
    no_symlink(dir, &["sig"])?;
    let d = no_symlink(dir, &["sig", date])?;
    std::fs::create_dir_all(&d).map_err(|_| e_export("서명 폴더를 만들 수 없다"))?;
    let p = no_symlink(dir, &["sig", date, &format!("{acct}.jsonl")])?;
    let (have, ends_nl) = existing_sigs(&p)?;
    let mut add = String::new();
    if !ends_nl {
        add.push('\n');
    }
    let mut n = 0;
    for r in todo {
        let att = if r.has_att {
            Some(att_of(&r.id)?)
        } else {
            None
        };
        let sl = k.sig_line(&r.id, &r.line, att.as_deref());
        if let Some(old) = have.get(&r.id) {
            if old.kid == sl.kid && old.h != sl.h {
                return Err(RelayErr::new(
                    409,
                    "conflict",
                    "백업에 같은 id의 다른 서명이 있다(변조 의심 — 고치지 않는다)",
                ));
            }
            continue;
        }
        add.push_str(&serde_json::to_string(&sl).map_err(|_| e_export("서명 줄을 만들 수 없다"))?);
        add.push('\n');
        n += 1;
    }
    if n == 0 {
        return Ok(0);
    }
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&p)
        .map_err(|_| e_export("서명 파일을 열 수 없다"))?;
    f.write_all(add.as_bytes())
        .map_err(|_| e_export("서명 파일을 쓸 수 없다"))?;
    Ok(n)
}

fn e_export(msg: impl Into<String>) -> RelayErr {
    RelayErr::new(500, "export", msg)
}

/// `base` 아래 상대 경로의 각 칸이 심볼릭 링크가 아닌지(백업 사본 밖으로 쓰지 않게). 없는 칸은 괜찮다.
fn no_symlink(base: &Path, rel: &[&str]) -> Result<PathBuf, RelayErr> {
    let mut p = base.to_path_buf();
    for c in rel {
        p.push(c);
        if let Ok(m) = std::fs::symlink_metadata(&p) {
            if m.file_type().is_symlink() {
                return Err(e_export("백업 사본에 심볼릭 링크 — 쓰지 않는다(값 숨김)"));
            }
        }
    }
    Ok(p)
}

/// 파일의 줄 id → 그 줄(읽을 수 없는 줄은 건너뜀 — 고치지 않는다). 끝이 줄바꿈으로 끝나는지도.
fn existing_ids(path: &Path) -> Result<(HashMap<String, String>, bool), RelayErr> {
    existing_ids_cap(path, MAX_FILE)
}

/// `existing_ids` + 읽기 상한(다리는 컨테이너 메모리 한도 때문에 작게 — 넘으면 실패해 경보).
fn existing_ids_cap(path: &Path, cap: u64) -> Result<(HashMap<String, String>, bool), RelayErr> {
    let Ok(f) = std::fs::File::open(path) else {
        return Ok((HashMap::new(), true));
    };
    let meta = f
        .metadata()
        .map_err(|_| e_export("백업 파일을 읽을 수 없다"))?;
    if meta.len() > cap {
        return Err(e_export("백업 파일이 너무 크다"));
    }
    let mut s = String::new();
    f.take(cap)
        .read_to_string(&mut s)
        .map_err(|_| e_export("백업 파일이 UTF-8이 아니다"))?;
    let mut ids = HashMap::new();
    for l in s.lines() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(l) {
            if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
                ids.entry(id.to_string()).or_insert_with(|| l.to_string());
            }
        }
    }
    Ok((ids, s.is_empty() || s.ends_with('\n')))
}

impl RelayDb {
    /// 마지막 성공 회차가 포함한 `msg.seq`(없으면 0).
    pub fn backup_watermark(&self) -> Result<i64, RelayErr> {
        Ok(self.conn.query_row(
            "SELECT COALESCE(MAX(upto), 0) FROM backup_run WHERE ok = 1",
            [],
            |r| r.get(0),
        )?)
    }

    /// 백업 상태. 회차 기록이 하나도 없으면 없음(백업 작업이 아직 돌지 않음 — 관리자 API `backup: null`).
    pub fn backup_status(&self, now: i64) -> Result<Option<BackupStatus>, RelayErr> {
        let last: Option<i64> = self
            .conn
            .query_row(
                "SELECT ok FROM backup_run ORDER BY seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .ok();
        let Some(last_ok) = last else {
            return Ok(None);
        };
        let last_ok_ts: Option<i64> =
            self.conn
                .query_row("SELECT MAX(ts) FROM backup_run WHERE ok = 1", [], |r| {
                    r.get(0)
                })?;
        let wm = self.backup_watermark()?;
        let oldest: Option<i64> =
            self.conn
                .query_row("SELECT MIN(ts) FROM msg WHERE seq > ?1", params![wm], |r| {
                    r.get(0)
                })?;
        let lag_s = oldest.map(|t| (now - t).max(0) / 1000).unwrap_or(0);
        Ok(Some(BackupStatus {
            last_ok_ts,
            lag_s,
            failing: last_ok == 0,
        }))
    }

    /// 회차 결과 한 줄(추가 전용). 성공이면 `upto`는 내보내기가 돌려준 값(지금 최대 순번 이하, 지난 성공 이상),
    /// 실패면 지난 성공 값을 그대로 적는다. `code`는 영소문자·_ 32자 안(값·경로를 넣지 않는다).
    pub fn backup_mark(
        &self,
        now: i64,
        ok: bool,
        upto: Option<i64>,
        code: &str,
    ) -> Result<(), RelayErr> {
        if code.is_empty()
            || code.len() > 32
            || !code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            return Err(RelayErr::new(
                400,
                "bad_code",
                "사유 코드는 영소문자·_ 32자 안",
            ));
        }
        let wm = self.backup_watermark()?;
        let upto = if ok {
            let u =
                upto.ok_or_else(|| RelayErr::new(400, "bad_upto", "성공에는 upto가 필요하다"))?;
            if u < wm || u > self.max_seq()? {
                return Err(RelayErr::new(
                    400,
                    "bad_upto",
                    "upto가 지난 성공보다 작거나 지금 최대 순번보다 크다",
                ));
            }
            u
        } else {
            wm
        };
        self.conn.execute(
            "INSERT INTO backup_run(ts, ok, upto, code) VALUES (?1, ?2, ?3, ?4)",
            params![now, ok as i64, upto, code],
        )?;
        Ok(())
    }

    /// 지난 성공 뒤의 새 줄·첨부를 백업 사본 `dir`에 쓴다(git 모드와 같은 꼴, id로 중복 제거, 덧붙이기만).
    /// 같은 id의 첨부 파일이 이미 있는데 내용이 다르면 실패(변조 의심 — 고치지 않는다). 서명 없음 — `backup_export_signed`.
    pub fn backup_export(&self, dir: &Path) -> Result<ExportReport, RelayErr> {
        self.backup_export_signed(dir, None)
    }

    /// `backup_export` + 서버 줄(`-g` 없음·되살린 줄 아님)의 서명을 곁 파일 `sig/<날짜>/<계정>.jsonl`에(RELAY-BK-SIG).
    /// 첨부 본문은 줄과 따로 한 건씩 읽는다(한 회차 메모리 = 줄 배치 + 첨부 하나 — RELAY-BK-MEM).
    pub fn backup_export_signed(
        &self,
        dir: &Path,
        key: Option<&SigKey>,
    ) -> Result<ExportReport, RelayErr> {
        let meta = std::fs::symlink_metadata(dir).map_err(|_| e_export("백업 사본 폴더가 없다"))?;
        if !meta.is_dir() {
            return Err(e_export("백업 사본이 폴더가 아니다(심볼릭 링크 거부)"));
        }
        let wm = self.backup_watermark()?;
        let mut st = self.conn.prepare(
            "SELECT m.seq, m.id, m.ts, m.fr, m.line, a.id IS NOT NULL, r.id IS NOT NULL FROM msg m
             LEFT JOIN att a ON a.id = m.id LEFT JOIN restored r ON r.id = m.id
             WHERE m.seq > ?1 ORDER BY m.seq LIMIT ?2",
        )?;
        let rows: Vec<Row> = st
            .query_map(params![wm, EXPORT_BATCH], |r| {
                Ok(Row {
                    seq: r.get(0)?,
                    id: r.get(1)?,
                    ts: r.get(2)?,
                    fr: r.get(3)?,
                    line: r.get(4)?,
                    has_att: r.get(5)?,
                    restored: r.get(6)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut att_st = self.conn.prepare("SELECT body FROM att WHERE id = ?1")?;
        let mut att_of = |id: &str| -> Result<String, RelayErr> {
            Ok(att_st.query_row(params![id], |r| r.get(0))?)
        };
        let mut rep = ExportReport {
            conflicts: 0,
            upto: rows.last().map(|r| r.seq).unwrap_or(wm),
            lines: 0,
            atts: 0,
            skipped: 0,
            sigs: 0,
        };
        // 파일별로 모은다(날짜·계정) — 순서는 seq 순
        let mut files: BTreeMap<(String, String), Vec<&Row>> = BTreeMap::new();
        for r in &rows {
            let acct: String = r.fr.chars().take(1).collect();
            if crate::rules::acct_of_str(&acct).is_none() {
                return Err(e_export("이름 앞머리가 계정이 아니다"));
            }
            if !crate::rules::id_ok(&r.id) {
                return Err(e_export("id 형식이 아니다"));
            }
            files.entry((kst_date(r.ts), acct)).or_default().push(r);
        }
        // 첨부 먼저(줄이 att:를 가리키는데 첨부가 없는 순간이 백업에 생기지 않게)
        for r in &rows {
            if !r.has_att {
                continue;
            }
            let body = att_of(&r.id)?;
            let att_dir = no_symlink(dir, &["att"])?;
            std::fs::create_dir_all(&att_dir).map_err(|_| e_export("att 폴더를 만들 수 없다"))?;
            let p = no_symlink(dir, &["att", &format!("{}.txt", r.id)])?;
            match std::fs::read(&p) {
                Ok(have) => {
                    if have != body.as_bytes() {
                        return Err(RelayErr::new(
                            409,
                            "conflict",
                            "백업의 첨부가 DB와 다르다(변조 의심 — 고치지 않는다)",
                        ));
                    }
                }
                Err(_) => {
                    let mut f = std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&p)
                        .map_err(|_| e_export("첨부 파일을 만들 수 없다"))?;
                    f.write_all(body.as_bytes())
                        .map_err(|_| e_export("첨부 파일을 쓸 수 없다"))?;
                    rep.atts += 1;
                }
            }
        }
        for ((date, acct), rs) in &files {
            no_symlink(dir, &["msgs"])?;
            let d = no_symlink(dir, &["msgs", date])?;
            std::fs::create_dir_all(&d).map_err(|_| e_export("날짜 폴더를 만들 수 없다"))?;
            let p = no_symlink(dir, &["msgs", date, &format!("{acct}.jsonl")])?;
            let (have, ends_nl) = existing_ids(&p)?;
            let mut add = String::new();
            if !ends_nl {
                add.push('\n');
            }
            let mut n = 0;
            for r in rs {
                if let Some(old) = have.get(&r.id) {
                    // 같은 id에 다른 줄이 먼저 와 있으면(미리 써 둔 위조 줄 — 검토 H) 건너뛰지 않고 멈춘다
                    if *old != r.line {
                        return Err(RelayErr::new(
                            409,
                            "conflict",
                            "백업에 같은 id의 다른 줄이 있다(변조 의심 — 고치지 않는다)",
                        ));
                    }
                    rep.skipped += 1;
                    continue;
                }
                add.push_str(&r.line);
                add.push('\n');
                n += 1;
            }
            if n == 0 {
                continue;
            }
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(&p)
                .map_err(|_| e_export("백업 파일을 열 수 없다"))?;
            f.write_all(add.as_bytes())
                .map_err(|_| e_export("백업 파일을 쓸 수 없다"))?;
            rep.lines += n;
        }
        if let Some(k) = key {
            for ((date, acct), rs) in &files {
                rep.sigs += write_sigs(dir, date, acct, rs, k, &mut att_of)?;
            }
        }
        Ok(rep)
    }
}

impl RelayDb {
    /// 다리 경보(RELAY-BRIDGE M1): `S-server`가 명부의 지휘들(최대 16)에게 `alarm` 한 줄. 사람(지휘)의 수신함에 닿는다.
    /// 값은 코드·횟수뿐(줄 내용·이름을 싣지 않는다). 서버 id로 들어가 다음 회차에 git에도 복사된다.
    pub fn bridge_alarm(&mut self, code: &str, count: u32, now: i64) -> Result<String, RelayErr> {
        if code.is_empty()
            || code.len() > 40
            || !code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
        {
            return Err(RelayErr::new(
                400,
                "bad_code",
                "경보 코드는 소문자·_ 40자 안",
            ));
        }
        let leads: Vec<String> = self
            .roster_list()?
            .into_iter()
            .filter(|(_, r)| r == "lead")
            .map(|(n, _)| n)
            .take(crate::rules::MAX_TO)
            .collect();
        let server = self
            .roster_list()?
            .into_iter()
            .find(|(_, r)| r == "server")
            .map(|(n, _)| n)
            .ok_or_else(|| RelayErr::new(400, "no_server", "명부에 서버 이름이 없다"))?;
        if leads.is_empty() {
            return Err(RelayErr::new(400, "no_lead", "명부에 지휘가 없다"));
        }
        let tok = crate::db::Tok {
            short: "bridge".into(),
            acct: server.chars().next().unwrap_or('S'),
            role: crate::rules::Role::Server,
        };
        let m = crate::db::NewMsg {
            fr: server,
            to: leads,
            k: "alarm".into(),
            t: "RELAY-BRIDGE".into(),
            s: format!("relay-bridge 경보 {code} {count}건 — 사람이 확인(docs/concepts.md 다리 복구). 정당한 줄을 다시 읽으려면 사본의 .git/relay-bridge-restored 삭제"),
            ..crate::db::NewMsg::default()
        };
        Ok(self.post(&tok, &m, now)?.id)
    }

    /// 서버 → git 다리(RELAY-BRIDGE): 서버가 쓴 줄 **전부**(전체 복사 — git이 전체 기록을 유지해 서버가 멈춰도 git으로 일할 수 있다)를 `dir`(relay-live 작업 사본)에
    /// **원래 서버 id·줄 그대로** 덧붙인다(첨부 `att/<id>.txt` 포함). `-g` 줄(git 모드가 쓴 것)은 보내지 않는다(고리 방지).
    /// 같은 id가 이미 있고 같은 줄이면 건너뜀(한 번만 — 재시작·재시도 멱등), 다른 줄이면 실패. `after` 이후 seq만 본다(최적화).
    /// 서명 없음 — git → 서버는 restore가 대상 DB의 같은 줄을 알아본다.
    pub fn bridge_export(&self, dir: &Path, after: i64) -> Result<ExportReport, RelayErr> {
        let meta = std::fs::symlink_metadata(dir).map_err(|_| e_export("사본 폴더가 없다"))?;
        if !meta.is_dir() {
            return Err(e_export("사본이 폴더가 아니다(심볼릭 링크 거부)"));
        }
        let mut st = self.conn.prepare(
            "SELECT m.seq, m.id, m.ts, m.fr, m.line, a.id IS NOT NULL FROM msg m
             LEFT JOIN att a ON a.id = m.id WHERE m.seq > ?1 ORDER BY m.seq LIMIT ?2",
        )?;
        let rows: Vec<Row> = st
            .query_map(params![after, EXPORT_BATCH], |r| {
                Ok(Row {
                    seq: r.get(0)?,
                    id: r.get(1)?,
                    ts: r.get(2)?,
                    fr: r.get(3)?,
                    line: r.get(4)?,
                    has_att: r.get(5)?,
                    restored: false,
                })
            })?
            .collect::<Result<_, _>>()?;
        let mut rep = ExportReport {
            conflicts: 0,
            upto: rows.last().map(|r| r.seq).unwrap_or(after),
            lines: 0,
            atts: 0,
            skipped: 0,
            sigs: 0,
        };
        let mut files: BTreeMap<(String, String), Vec<&Row>> = BTreeMap::new();
        for r in &rows {
            if r.id.ends_with("-g") {
                continue;
            }
            let acct: String = r.fr.chars().take(1).collect();
            if crate::rules::acct_of_str(&acct).is_none() || !crate::rules::id_ok(&r.id) {
                return Err(e_export("이름 앞머리·id 형식이 아니다"));
            }
            files.entry((kst_date(r.ts), acct)).or_default().push(r);
        }
        // 파일 모양(링크·8MB 초과·비UTF-8·폴더 링크) 하나로 전체가 멈추지 않게 — 문제가 있는 파일의 서버 줄만 `conflicts`로 세고 건너뛴다(경보는 부른 쪽).
        let mut skip_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut att_st = self.conn.prepare("SELECT body FROM att WHERE id = ?1")?;
        for rs in files.values() {
            for r in rs.iter().filter(|r| r.has_att) {
                let body: String = att_st.query_row(params![r.id], |x| x.get(0))?;
                let res = (|| -> Result<bool, RelayErr> {
                    no_symlink(dir, &["att"])?;
                    std::fs::create_dir_all(dir.join("att"))
                        .map_err(|_| e_export("att 폴더를 만들 수 없다"))?;
                    let p = no_symlink(dir, &["att", &format!("{}.txt", r.id)])?;
                    match std::fs::read(&p) {
                        Ok(have) => Ok(have == body.as_bytes()), // false = 다름(변조 의심)
                        Err(_) => {
                            std::fs::write(&p, body.as_bytes())
                                .map_err(|_| e_export("첨부 파일을 쓸 수 없다"))?;
                            rep.atts += 1;
                            Ok(true)
                        }
                    }
                })();
                if !res.unwrap_or(false) {
                    skip_ids.insert(r.id.clone());
                    rep.conflicts += 1;
                }
            }
        }
        for ((date, acct), rs) in &files {
            let res = (|| -> Result<(usize, usize, usize), RelayErr> {
                no_symlink(dir, &["msgs"])?;
                let d = no_symlink(dir, &["msgs", date])?;
                std::fs::create_dir_all(&d).map_err(|_| e_export("날짜 폴더를 만들 수 없다"))?;
                let p = no_symlink(dir, &["msgs", date, &format!("{acct}.jsonl")])?;
                let (have, ends_nl) = existing_ids_cap(&p, BRIDGE_MAX_FILE)?;
                let mut add = String::new();
                if !ends_nl {
                    add.push('\n');
                }
                let (mut n, mut skipped, mut conflicts) = (0, 0, 0);
                for r in rs {
                    if skip_ids.contains(&r.id) {
                        continue;
                    }
                    if let Some(old) = have.get(&r.id) {
                        if *old != r.line {
                            // 서버 id를 git에 먼저 선점한 줄(변조 의심): 그 id만 건너뛰고 센다
                            conflicts += 1;
                        } else {
                            skipped += 1;
                        }
                        continue;
                    }
                    add.push_str(&r.line);
                    add.push('\n');
                    n += 1;
                }
                if n > 0 {
                    let mut f = std::fs::OpenOptions::new()
                        .append(true)
                        .create(true)
                        .open(&p)
                        .map_err(|_| e_export("파일을 열 수 없다"))?;
                    f.write_all(add.as_bytes())
                        .map_err(|_| e_export("파일을 쓸 수 없다"))?;
                }
                Ok((n, skipped, conflicts))
            })();
            match res {
                Ok((n, skipped, conflicts)) => {
                    rep.lines += n;
                    rep.skipped += skipped;
                    rep.conflicts += conflicts;
                }
                // 이 파일 모양이 문제 — 이 파일의 서버 줄만 센다(다른 파일은 계속)
                Err(_) => rep.conflicts += rs.iter().filter(|r| !skip_ids.contains(&r.id)).count(),
            }
        }
        Ok(rep)
    }
}
