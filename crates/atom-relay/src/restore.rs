//! restore — 백업(`relay` 브랜치 사본)에서 `relay.db`를 되살린다(설계(docs/concepts.md) "relay.db를 잃어도 브랜치에서 다시 만든다", AB3a-3).
//!
//! 백업 사본은 **믿지 않는 입력**이다(브랜치에 push할 수 있는 누구나 줄을 쓸 수 있다 — 6-1절 "git 모드에서 지켜지지 않는 것").
//! 그래서 서버가 쓰기 때 강제하는 규칙을 줄마다 다시 검사하고, 하나라도 어긋나면 **아무것도 쓰지 않는다**(한 트랜잭션):
//! - 파일 배치: `msgs/<YYYY-MM-DD>/<계정>.jsonl`(계정 = `rules::acct_ok` 대문자 한 글자)·`att/<id>.txt`만 읽는다(심볼릭 링크·그 밖 파일은 건너뛰고 개수만 알림).
//! - 감시 기록 `hb/<YYYY-MM-DD>/<계정>.jsonl`(git 모드 `relay watch`의 `{"fr","ts"}` — RELAY-WATCH 2단계): 이름별 가장 늦은 시각을
//!   감시 시각 표(`watch_seen`)에 넣는다(더 큰 값만). 메시지가 아닌 상태라 줄이 틀려도 restore를 멈추지 않고 `hb_bad`로 센다
//!   (이름 형식·계정 = 파일·날짜 = 폴더·미래 아님·대상 DB **명부** 이름 — 하위 이름은 받지 않음, 검토 M1). 못 읽는 파일도 센다.
//! - 줄: 모르는 열쇠 거부, id = `<fr>-<KST 날짜>-<4자리>[-g]`이고 날짜가 `ts`·폴더와 맞음, 계정 = 파일 이름,
//!   이름·종류·권한표(명부는 **대상 DB의 명부** — 백업의 `roster.toml`을 믿지 않는다)·받는 쪽·주제·요약(비밀·상한·표시 속임)·`ref`·기한·`u`·`qt`.
//! - 첨부: 그 줄의 `ref`에 `att:<자기 id>`가 있을 때만, ≤64KB 글, 가림 규칙을 다시 돌려도 바뀌지 않아야 함(비밀이 남아 있지 않음).
//! - 멱등: 대상 DB에 같은 id가 이미 있으면 같은 줄일 때 건너뛰고, 다르면 실패. 줄은 정규 꼴로 다시 써서 저장한다
//!   (서버가 쓴 줄은 바이트까지 같다 — 왕복 시험).

use crate::db::{kst_date, RelayDb, RelayErr};
use crate::rules::{self, Role, MAX_ATT, MAX_REFS, MAX_S, MAX_TO};
use crate::sig::{SigKey, SigLine};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// 줄 하나의 최대 바이트(요약 400 + 받는 쪽·ref 여유).
pub const MAX_LINE: usize = 8 * 1024;
/// 파일 하나의 최대 바이트.
pub const MAX_FILE: u64 = 256 * 1024 * 1024;
/// 한 번의 restore가 읽는 총량 상한(줄·첨부·서명 파일 합 — 넘으면 아무것도 쓰지 않고 실패, RELAY-BK-MEM).
/// 백업을 날짜 범위로 나눠(폴더를 복사해) 여러 번 돌리면 된다(멱등).
pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;

/// restore 선택.
#[derive(Debug, Clone, Copy)]
pub struct RestoreOpts<'a> {
    /// 서명 없는 서버 줄도 받는다(운영자가 "백업 저장소는 서버 키만 쓴다"를 확인 — 17절 R2). 서명이 **틀린** 줄은 이것과 무관하게 실패.
    pub trust_server: bool,
    /// 서버 줄 서명 키(RELAY-BK-SIG). 이 키로 서명이 맞는 서버 줄은 `trust_server` 없이 받는다.
    pub key: Option<&'a SigKey>,
    /// 읽기 총량 상한(바이트).
    pub max_total: u64,
    /// 파일 하나의 읽기 상한(바이트) — 다리는 작게(메모리 한도, RELAY-BRIDGE M2).
    pub max_file: u64,
    /// 받을 계정 글자(예 `"CD"`). 정해지면 그 밖 계정의 파일(msgs·hb)은 읽지 않고 `rejected_acct`로 센다 —
    /// git 쓰기 권한만으로 서버 모드 이름을 사칭하지 못하게(RELAY-BRIDGE H1). 없으면 모든 계정(옛 동작).
    pub accept_accts: Option<&'a str>,
    /// 다리 모드: 나쁜 줄·첨부·파일은 전체를 멈추지 않고 격리(`quarantined`)하고 그 줄에 답한 사슬도 뺀다. 나머지는 계속 넣는다.
    pub lenient: bool,
    /// 읽을 파일(백업 사본 기준 상대 경로, 예 `msgs/2026-12-01/C.jsonl`)만 읽는다 — 기준점 뒤에 바뀐 파일만(RELAY-BRIDGE M2).
    pub only: Option<&'a std::collections::HashSet<String>>,
}

impl Default for RestoreOpts<'_> {
    fn default() -> Self {
        RestoreOpts {
            trust_server: false,
            key: None,
            max_total: MAX_TOTAL,
            max_file: MAX_FILE,
            accept_accts: None,
            lenient: false,
            only: None,
        }
    }
}

/// 백업 줄(git 모드·서버 같은 열쇠 — 모르는 열쇠 거부). 빠진 칸·`null`·`0`을 받아들인다.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InLine {
    id: String,
    ts: i64,
    fr: String,
    to: Vec<String>,
    k: String,
    t: String,
    #[serde(default)]
    re: Option<String>,
    s: String,
    #[serde(default, rename = "ref")]
    refs: Option<Vec<String>>,
    #[serde(default)]
    due: Option<String>,
    #[serde(default)]
    u: Option<u8>,
    #[serde(default)]
    qt: Option<u8>,
}

/// 저장 꼴(서버 `db::Line`과 같은 열쇠·순서 — 빈 칸 생략).
#[derive(Serialize)]
struct OutLine<'a> {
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

/// restore 결과.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    /// 새로 넣은 줄.
    pub lines: usize,
    /// 새로 넣은 첨부.
    pub atts: usize,
    /// 이미 같은 줄이 있어 건너뜀(멱등).
    pub same: usize,
    /// 약속한 배치 밖이라 읽지 않은 파일(심볼릭 링크 포함).
    pub ignored: usize,
    /// 서명이 없어(또는 다른 키라) `--trust-server-lines` 없이 건너뛴 서버 줄(`-g` 없는 id)과 그 줄에 답한 줄.
    pub skipped_server: usize,
    /// 서명 키로 검증해 받은 서버 줄(새로 넣은 줄·이미 있던 같은 줄 모두).
    pub verified: usize,
    /// 형식이 틀린 서명 줄 + 서명이 맞지 않아 건너뛴 서버 줄(믿음 플래그 없을 때 — 변조 흔적).
    pub bad_sig: usize,
    /// 감시 기록(`hb/`)에서 감시 시각을 되살린 이름 수.
    pub hb: usize,
    /// 받지 않은 감시 기록 줄(형식·계정·날짜·미래·모르는 이름).
    pub hb_bad: usize,
    /// 다리 모드에서 격리한 줄·첨부·파일(답 사슬 포함).
    pub quarantined: usize,
    /// 받을 계정 밖 사칭으로 세어 받지 않은 것: msgs는 줄 수(DB와 같은 다리 복사 줄은 제외), hb는 파일 수.
    pub rejected_acct: usize,
    /// 격리 사유(위치·사유만, 값 없음 — 앞 50건).
    pub quarantine_log: Vec<String>,
}

fn quar(rep: &mut RestoreReport, msg: String) {
    rep.quarantined += 1;
    if rep.quarantine_log.len() < 50 {
        rep.quarantine_log.push(msg);
    }
}

/// 날짜 폴더 아래 파일 목록(`<sub>/<날짜>/<이름>`). `only`가 있으면 그 목록의 것만.
fn list_dated(
    dir: &Path,
    sub: &str,
    only: Option<&std::collections::HashSet<String>>,
    rep: &mut RestoreReport,
) -> Result<Vec<(String, String, std::path::PathBuf)>, RelayErr> {
    let base = dir.join(sub);
    let mut out = Vec::new();
    match only {
        None => {
            if is_dir_plain(&base) {
                for (date, dp) in sorted_entries(&base)? {
                    if !rules::date_ok(&date) || !is_dir_plain(&dp) {
                        rep.ignored += 1;
                        continue;
                    }
                    for (fname, fp) in sorted_entries(&dp)? {
                        out.push((date.clone(), fname, fp));
                    }
                }
            } else if base.exists() {
                rep.ignored += 1;
            }
        }
        Some(set) => {
            let pre = format!("{sub}/");
            let mut v: Vec<&String> = set.iter().filter(|p| p.starts_with(&pre)).collect();
            v.sort();
            for rel in v {
                let parts: Vec<&str> = rel[pre.len()..].split('/').collect();
                if parts.len() != 2 || !rules::date_ok(parts[0]) {
                    rep.ignored += 1;
                    continue;
                }
                let dp = base.join(parts[0]);
                if !is_dir_plain(&base) || !is_dir_plain(&dp) {
                    rep.ignored += 1;
                    continue;
                }
                let fp = dp.join(parts[1]);
                if std::fs::symlink_metadata(&fp).is_err() {
                    continue; // 지워진 파일
                }
                out.push((parts[0].to_string(), parts[1].to_string(), fp));
            }
        }
    }
    Ok(out)
}

/// 감시 기록 한 줄(git 모드 `hb/` — 열쇠 둘, 모르는 열쇠 거부).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HbLine {
    fr: String,
    ts: i64,
}

/// 감시 시각이 지금보다 앞서도 받는 여유(시계 차이).
const HB_FUTURE_SLACK_MS: i64 = 5 * 60_000;
/// 감시 기록 파일 하나의 상한(15분마다 한 줄 × 하루 × 이름 몇 — 넉넉히).
const HB_MAX_FILE: u64 = 4 * 1024 * 1024;

struct Parsed {
    id: String,
    ts: i64,
    fr: String,
    to: String,
    k: String,
    t: String,
    re: Option<String>,
    line: String,
    att_ref: bool,
    role: Role,
    server: bool,
}

/// 오류: 위치(파일 상대 경로·줄 번호)와 사유만 — 값은 찍지 않는다.
fn bad(at: &str, why: &str) -> RelayErr {
    RelayErr::new(400, "restore_bad", format!("{at}: {why}(값 숨김)"))
}

fn is_dir_plain(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.is_dir())
        .unwrap_or(false)
}
fn is_file_plain(p: &Path) -> bool {
    std::fs::symlink_metadata(p)
        .map(|m| m.is_file())
        .unwrap_or(false)
}

fn read_capped(p: &Path, cap: u64, at: &str, budget: &mut u64) -> Result<String, RelayErr> {
    let len = std::fs::symlink_metadata(p)
        .map(|m| m.len())
        .map_err(|_| bad(at, "읽을 수 없다"))?;
    if len > cap {
        return Err(bad(at, "파일이 상한보다 크다"));
    }
    if len > *budget {
        return Err(bad(
            at,
            "백업 총량이 restore 상한보다 크다 — 날짜 범위로 나눠 돌린다",
        ));
    }
    *budget -= len;
    // 본 길이만큼만 읽는다(재고 읽는 사이에 커져도 예산을 넘지 않게 — 검토 L4)
    let mut b = Vec::with_capacity(len as usize);
    std::io::Read::read_to_end(
        &mut std::io::Read::take(
            std::fs::File::open(p).map_err(|_| bad(at, "읽을 수 없다"))?,
            len,
        ),
        &mut b,
    )
    .map_err(|_| bad(at, "읽을 수 없다"))?;
    String::from_utf8(b).map_err(|_| bad(at, "UTF-8이 아니다"))
}

fn sorted_entries(p: &Path) -> Result<Vec<(String, std::path::PathBuf)>, RelayErr> {
    let mut v = Vec::new();
    let rd = std::fs::read_dir(p).map_err(|_| bad("-", "폴더를 읽을 수 없다"))?;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        v.push((name, e.path()));
    }
    v.sort();
    Ok(v)
}

/// 이름의 역할(대상 DB 명부 → 없으면 하위 이름 규칙 — 그 계정이 대상 DB 명부에 있을 때만, RELAY-ACCOUNTS). 모르면 없음.
fn role_of(db: &RelayDb, name: &str) -> Result<Option<Role>, RelayErr> {
    db.role_of(name)
}

fn check_line(
    db: &RelayDb,
    raw: &str,
    at: &str,
    date: &str,
    acct: &str,
    now: i64,
) -> Result<Parsed, RelayErr> {
    if raw.len() > MAX_LINE {
        return Err(bad(at, "줄이 너무 길다"));
    }
    let m: InLine =
        serde_json::from_str(raw).map_err(|_| bad(at, "줄 형식(모르는 열쇠·빠진 칸·JSON)"))?;
    if !rules::name_ok(&m.fr) || !m.fr.starts_with(acct) {
        return Err(bad(at, "보낸 이름 형식·계정이 파일과 다르다"));
    }
    let d = kst_date(m.ts);
    if d != date {
        return Err(bad(at, "시각의 KST 날짜가 폴더와 다르다"));
    }
    let want = format!("{}-{}-", m.fr, d.replace('-', ""));
    let tail =
        m.id.strip_prefix(&want)
            .ok_or_else(|| bad(at, "id가 보낸 이름·날짜와 맞지 않다"))?;
    let num = tail.strip_suffix("-g").unwrap_or(tail);
    // `-g` 없는 id = 서버가 인증해 쓴 줄이라는 주장 — 백업 브랜치에 push할 수 있는 누구나 쓸 수 있으므로
    // 운영자가 "이 백업 저장소는 서버 키만 쓴다(17절 R2)"를 확인했을 때(`trust_server`)만 넣고, 아니면 건너뛰고 센다(검토 H·L-1)
    let server = num.len() == tail.len();
    if m.ts > now + 86_400_000 {
        return Err(bad(at, "미래 시각"));
    }
    if num.len() != 4 || !num.bytes().all(|b| b.is_ascii_digit()) || num == "0000" {
        return Err(bad(at, "id 순번 형식"));
    }
    let role = role_of(db, &m.fr)?.ok_or_else(|| {
        if rules::is_sub_name(&m.fr) {
            // 하위 이름은 명부에 넣지 않는다 — 그 계정이 살아 있으려면 계정의 지휘를 넣는다(검토 L3)
            bad(at, "하위 줄의 계정이 대상 DB 명부에 없다 — 그 계정의 지휘(<계정>-…)를 atom-relay roster add 먼저")
        } else {
            bad(at, "보낸 이름이 대상 DB 명부에 없다 — atom-relay roster add 먼저")
        }
    })?;
    if !rules::KINDS.contains(&m.k.as_str()) || !rules::may(role, &m.k) {
        return Err(bad(at, "모르는 종류·권한표 밖 종류"));
    }
    if m.to.is_empty() || m.to.len() > MAX_TO {
        return Err(bad(at, "받는 쪽 수"));
    }
    for x in &m.to {
        match x.as_str() {
            "*" if role == Role::Lead => {}
            x if rules::acct_broadcast(x).is_some()
                && db.acct_active(x.chars().next().unwrap_or('-'))?
                && (role == Role::Lead || x.starts_with(acct)) => {}
            n if rules::name_ok(n) && role_of(db, n)?.is_some() => {}
            _ => return Err(bad(at, "받는 쪽(형식·명부·권한)")),
        }
    }
    if !rules::t_ok(&m.t) {
        return Err(bad(at, "주제 형식·비밀 모양"));
    }
    let refs = m.refs.clone().unwrap_or_default();
    let u = m.u.unwrap_or(0);
    let qt = m.qt.unwrap_or(0);
    if u > 1 || qt > 1 {
        return Err(bad(at, "u·qt는 0 또는 1"));
    }
    rules::check_text("요약", &m.s, MAX_S, m.k == "ack")
        .map_err(|_| bad(at, "요약(상한·비밀·표시 속임 글자)"))?;
    if m.k == "user" && !rules::has_date(&m.s) {
        return Err(bad(at, "user에 원문 날짜가 없다"));
    }
    if matches!(m.k.as_str(), "ack" | "ans" | "done") && m.re.is_none() {
        return Err(bad(at, "답에 re가 없다"));
    }
    if let Some(re) = &m.re {
        if !rules::id_ok(re) {
            return Err(bad(at, "re 형식"));
        }
    }
    if let Some(d) = &m.due {
        if !rules::date_ok(d) {
            return Err(bad(at, "기한 형식"));
        }
    }
    if refs.len() > MAX_REFS {
        return Err(bad(at, "ref 개수"));
    }
    let own_att = format!("att:{}", m.id);
    let mut att_ref = false;
    for r in &refs {
        if r.starts_with("att:") {
            if *r != own_att || att_ref {
                return Err(bad(at, "ref att:는 자기 id 하나만"));
            }
            att_ref = true;
            continue;
        }
        rules::check_ref(r).map_err(|_| bad(at, "ref 형식·비밀"))?;
    }
    // 하위의 첨부는 자동 첨부 꼴만(가림 첨부 put은 서버·지휘만 — 서버 put_forbidden과 같게, 검토 L)
    if att_ref && role == Role::Sub && !m.s.ends_with(&format!(" (전문: relay att {})", m.id)) {
        return Err(bad(at, "하위 줄의 첨부는 자동 첨부 꼴만"));
    }
    let line = serde_json::to_string(&OutLine {
        id: &m.id,
        ts: m.ts,
        fr: &m.fr,
        to: &m.to,
        k: &m.k,
        t: &m.t,
        re: m.re.as_deref(),
        s: &m.s,
        refs: &refs,
        due: m.due.as_deref(),
        u,
        qt,
    })
    .map_err(|_| bad(at, "줄을 만들 수 없다"))?;
    Ok(Parsed {
        to: m.to.join(","),
        id: m.id,
        ts: m.ts,
        fr: m.fr,
        k: m.k,
        t: m.t,
        re: m.re,
        line,
        att_ref,
        role,
        server,
    })
}

/// 서명 곁 파일(`sig/<날짜>/<계정>.jsonl`)에서 이 키(`kid`)의 서명만 모은다: id → h.
/// 같은 id·같은 키에 다른 서명 두 개 = 실패. 형식이 틀린 줄 = 실패(믿지 않는 입력 — 값은 찍지 않음).
/// 백업에 없는 줄의 서명·다른 키의 서명은 무시한다. 약속 밖 파일은 `ignored`에 센다.
fn read_sigs(
    dir: &Path,
    k: &SigKey,
    seen: &HashMap<String, usize>,
    budget: &mut u64,
    rep: &mut RestoreReport,
) -> Result<HashMap<String, std::collections::HashSet<String>>, RelayErr> {
    let mut out: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
    let sigd = dir.join("sig");
    if !is_dir_plain(&sigd) {
        if sigd.exists() {
            rep.ignored += 1;
        }
        return Ok(out);
    }
    for (date, dp) in sorted_entries(&sigd)? {
        if !rules::date_ok(&date) || !is_dir_plain(&dp) {
            rep.ignored += 1;
            continue;
        }
        for (fname, fp) in sorted_entries(&dp)? {
            if rules::acct_file(&fname).is_none() || !is_file_plain(&fp) {
                rep.ignored += 1;
                continue;
            }
            let rel = format!("sig/{date}/{fname}");
            let body = read_capped(&fp, MAX_FILE, &rel, budget)?;
            for raw in body.lines() {
                if raw.is_empty() {
                    continue;
                }
                // 형식이 틀린 서명 줄은 세고 건너뛴다(push만 할 수 있는 쪽이 restore 전체를 멈추지 못하게 — 검토 L1)
                let Some(sl) = (raw.len() <= 512)
                    .then(|| serde_json::from_str::<SigLine>(raw).ok())
                    .flatten()
                else {
                    rep.bad_sig += 1;
                    continue;
                };
                if sl.kid != k.kid() || !seen.contains_key(&sl.id) {
                    continue;
                }
                // 위치(날짜·계정 파일)는 검사하지 않는다 — 서명이 줄 내용(id·시각·이름 포함)에 묶여 옮겨 써도 소용없다.
                // 같은 id에 여러 서명이 있으면 모두 모은다 — 하나라도 맞으면 서명된 줄(가짜를 덧붙여 진짜를 밀어내지 못하게)
                // 중복은 해시 집합으로 걸러 O(1)(한 id에 수백만 줄을 붙여 느리게 만들지 못하게 — 재검토 L-a).
                // 개수 상한은 두지 않는다 — 가짜 서명을 먼저 붙여 진짜를 밀어내지 못하게. 검증은 맞는 것을 찾으면 멈춘다
                out.entry(sl.id).or_default().insert(sl.h);
            }
        }
    }
    Ok(out)
}

impl RelayDb {
    /// 백업 사본 `dir`에서 되살린다(검증 → 한 트랜잭션, 멱등). 대상 DB의 명부가 먼저 있어야 한다.
    /// `trust_server`: `-g` 없는(서버가 쓴) 줄도 받는다 — 백업 저장소에 서버 키만 쓸 수 있을 때(17절 R2)만 켠다.
    /// 새로 넣은 줄은 `restored` 표에 남는다(백업에서 되살림 — 서버가 다시 인증한 줄이 아님).
    pub fn restore_from(
        &mut self,
        dir: &Path,
        now: i64,
        trust_server: bool,
    ) -> Result<RestoreReport, RelayErr> {
        self.restore_with(
            dir,
            now,
            &RestoreOpts {
                trust_server,
                ..RestoreOpts::default()
            },
        )
    }

    /// `restore_from` + 서명 검증·총량 상한(RELAY-BK-SIG·BK-MEM). 서버 줄은 ① 키로 서명이 맞으면 받고 ② 같은 키의 서명이
    /// 틀리면 **전체 실패**(변조) ③ 서명이 없거나 다른 키면 `trust_server`일 때만 받고 아니면 건너뛰고 센다.
    pub fn restore_with(
        &mut self,
        dir: &Path,
        now: i64,
        opts: &RestoreOpts<'_>,
    ) -> Result<RestoreReport, RelayErr> {
        let trust_server = opts.trust_server;
        let lenient = opts.lenient;
        let accept = |acct: &str| opts.accept_accts.is_none_or(|a| a.contains(acct));
        let mut budget = opts.max_total;
        if !is_dir_plain(dir) {
            return Err(bad("-", "백업 사본 폴더가 아니다(심볼릭 링크 거부)"));
        }
        let mut rep = RestoreReport {
            lines: 0,
            atts: 0,
            same: 0,
            ignored: 0,
            skipped_server: 0,
            verified: 0,
            bad_sig: 0,
            hb: 0,
            hb_bad: 0,
            quarantined: 0,
            rejected_acct: 0,
            quarantine_log: Vec::new(),
        };
        let mut parsed: Vec<Parsed> = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        let mut bad_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for (date, fname, fp) in list_dated(dir, "msgs", opts.only, &mut rep)? {
            let acct = match rules::acct_file(&fname) {
                Some(_) => &fname[..1],
                None => {
                    rep.ignored += 1;
                    continue;
                }
            };
            if !is_file_plain(&fp) {
                rep.ignored += 1;
                continue;
            }
            let rel = format!("msgs/{date}/{fname}");
            if !accept(acct) {
                // 서버 모드 계정 파일: 다리가 덧붙인 서버 줄(대상 DB와 바이트까지 같음)만 정상이다. 그 밖의 줄은 사칭 —
                // 읽지도 넣지도 않고 줄 수만 센다(RELAY-BRIDGE H1).
                match read_capped(&fp, opts.max_file, &rel, &mut budget) {
                    Ok(body) => {
                        for raw in body.lines().filter(|l| !l.is_empty()) {
                            let id = serde_json::from_str::<serde_json::Value>(raw)
                                .ok()
                                .and_then(|v| {
                                    v.get("id").and_then(|x| x.as_str()).map(str::to_string)
                                });
                            let same = match id {
                                Some(id) => {
                                    let have: Option<String> = self
                                        .conn
                                        .query_row(
                                            "SELECT line FROM msg WHERE id = ?1",
                                            params![id],
                                            |r| r.get(0),
                                        )
                                        .ok();
                                    have.as_deref() == Some(raw)
                                }
                                None => false,
                            };
                            if !same {
                                rep.rejected_acct += 1;
                            }
                        }
                    }
                    Err(e) if lenient => quar(&mut rep, e.msg),
                    Err(e) => return Err(e),
                }
                continue;
            }
            let body = match read_capped(&fp, opts.max_file, &rel, &mut budget) {
                Ok(b) => b,
                // 총량 초과는 격리하지 않는다 — 정당한 파일이 영구히 빠지지 않게 실패로 멈추고(기준점 그대로) 다음 회차에 다시
                Err(e) if lenient && !e.msg.contains("총량") => {
                    quar(&mut rep, e.msg);
                    continue;
                }
                Err(e) => return Err(e),
            };
            for (i, raw) in body.lines().enumerate() {
                if raw.is_empty() {
                    continue;
                }
                let at = format!("{rel}:{}", i + 1);
                let p = match check_line(self, raw, &at, &date, acct, now) {
                    Ok(p) => p,
                    Err(e) if lenient => {
                        quar(&mut rep, e.msg);
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if let Some(&j) = seen.get(&p.id) {
                    if parsed[j].line != p.line {
                        if lenient {
                            quar(&mut rep, bad(&at, "같은 id에 다른 줄").msg);
                            continue;
                        }
                        return Err(bad(&at, "같은 id에 다른 줄"));
                    }
                    continue;
                }
                seen.insert(p.id.clone(), parsed.len());
                parsed.push(p);
            }
        }
        // 첨부: att/<id>.txt — 그 id의 줄이 att:<id>를 가리킬 때만
        let mut atts: BTreeMap<String, (String, i64)> = BTreeMap::new();
        let attd = dir.join("att");
        let att_files: Vec<(String, std::path::PathBuf)> = match opts.only {
            None => {
                if is_dir_plain(&attd) {
                    sorted_entries(&attd)?
                } else {
                    if attd.exists() {
                        rep.ignored += 1;
                    }
                    Vec::new()
                }
            }
            Some(set) => {
                // 바뀐 첨부 + 읽은 줄이 가리키는 첨부(안 바뀐 파일에 있어도 읽는다)
                let mut names: std::collections::BTreeSet<String> = set
                    .iter()
                    .filter_map(|p| p.strip_prefix("att/"))
                    .filter(|n| !n.contains('/'))
                    .map(str::to_string)
                    .collect();
                for p in parsed.iter().filter(|p| p.att_ref) {
                    names.insert(format!("{}.txt", p.id));
                }
                if is_dir_plain(&attd) {
                    names
                        .into_iter()
                        .map(|n| {
                            let q = attd.join(&n);
                            (n, q)
                        })
                        .filter(|(_, q)| std::fs::symlink_metadata(q).is_ok())
                        .collect()
                } else {
                    Vec::new()
                }
            }
        };
        for (fname, fp) in att_files {
            let Some(id) = fname.strip_suffix(".txt") else {
                rep.ignored += 1;
                continue;
            };
            if !rules::id_ok(id) || !is_file_plain(&fp) {
                rep.ignored += 1;
                continue;
            }
            if !accept(&id[..1]) {
                // 서버 모드 계정의 첨부: 다리가 복사한 것(대상 DB의 첨부와 같음)만 정상, 그 밖은 사칭으로 센다
                let have: Option<String> = self
                    .conn
                    .query_row("SELECT body FROM att WHERE id = ?1", params![id], |r| {
                        r.get(0)
                    })
                    .ok();
                let same = match (
                    have,
                    read_capped(&fp, MAX_ATT as u64, &format!("att/{fname}"), &mut budget),
                ) {
                    (Some(h), Ok(b)) => h == b,
                    _ => false,
                };
                if !same {
                    rep.rejected_acct += 1;
                }
                continue;
            }
            let at = format!("att/{fname}");
            macro_rules! fail {
                ($why:expr, $drop:expr) => {{
                    if lenient {
                        quar(&mut rep, bad(&at, $why).msg);
                        if $drop {
                            bad_ids.insert(id.to_string());
                        }
                        continue;
                    }
                    return Err(bad(&at, $why));
                }};
            }
            let Some(&j) = seen.get(id) else {
                fail!("첨부의 줄이 백업에 없다", false)
            };
            if !parsed[j].att_ref {
                fail!("줄이 이 첨부를 가리키지 않는다", false)
            }
            let body = match read_capped(&fp, MAX_ATT as u64, &at, &mut budget) {
                Ok(b) => b,
                Err(e) if lenient => {
                    quar(&mut rep, e.msg);
                    bad_ids.insert(id.to_string());
                    continue;
                }
                Err(e) => return Err(e),
            };
            if body.is_empty() || body.contains('\0') {
                fail!("첨부가 비었거나 글이 아니다", true)
            }
            // 가림 규칙을 다시 돌려도 그대로여야 한다(비밀·표시 속임 글자가 남아 있지 않음, 정규 꼴)
            let (again, newly, _) = rules::mask_attachment(&body);
            if newly != 0 || again != body {
                fail!("첨부에 가려야 할 줄·글자가 있다", true)
            }
            let masked = body.lines().filter(|l| *l == "[가림]").count() as i64;
            atts.insert(id.to_string(), (body, masked));
        }
        // 감시 기록(hb/<날짜>/<계정>.jsonl) — 이름별 가장 늦은 시각
        let mut hb: BTreeMap<String, i64> = BTreeMap::new();
        for (date, fname, fp) in list_dated(dir, "hb", opts.only, &mut rep)? {
            let Some(acct) = rules::acct_file(&fname) else {
                rep.ignored += 1;
                continue;
            };
            if !accept(&fname[..1]) {
                rep.rejected_acct += 1;
                continue;
            }
            if !is_file_plain(&fp) {
                rep.ignored += 1;
                continue;
            }
            let rel = format!("hb/{date}/{fname}");
            // 감시 기록은 상태일 뿐 — 못 읽는 파일(비UTF-8·상한·총량)은 restore를 멈추지 않고 건너뛰고 센다(검토 L2)
            let Ok(body) = read_capped(&fp, HB_MAX_FILE.min(opts.max_file), &rel, &mut budget)
            else {
                rep.hb_bad += 1;
                continue;
            };
            for raw in body.lines().filter(|l| !l.is_empty()) {
                let ok = raw.len() <= MAX_LINE;
                let h = ok
                    .then(|| serde_json::from_str::<HbLine>(raw).ok())
                    .flatten();
                let good = match &h {
                    Some(h) => {
                        rules::name_ok(&h.fr)
                            && h.fr.starts_with(acct)
                            && h.ts >= 0
                            && h.ts <= now + HB_FUTURE_SLACK_MS
                            && kst_date(h.ts) == date
                            && self.roster_has(&h.fr)?
                    }
                    None => false,
                };
                match h {
                    Some(h) if good => {
                        let e = hb.entry(h.fr).or_insert(h.ts);
                        if h.ts > *e {
                            *e = h.ts;
                        }
                    }
                    _ => rep.hb_bad += 1,
                }
            }
        }
        for p in &parsed {
            if p.att_ref && !atts.contains_key(&p.id) {
                if lenient {
                    quar(&mut rep, bad(&p.id, "줄이 가리키는 첨부 파일이 없다").msg);
                    bad_ids.insert(p.id.clone());
                    continue;
                }
                return Err(bad(&p.id, "줄이 가리키는 첨부 파일이 없다"));
            }
        }
        // 서명: 키가 있으면 sig/<날짜>/<계정>.jsonl을 읽어 서버 줄마다 검증(이 키의 서명만 — 다른 키는 서명 없음으로)
        let mut signed: std::collections::HashSet<String> = std::collections::HashSet::new();
        if let Some(k) = opts.key {
            let sigs = read_sigs(dir, k, &seen, &mut budget, &mut rep)?;
            for p in parsed.iter().filter(|p| p.server) {
                let Some(hs) = sigs.get(&p.id) else { continue };
                let att = atts.get(&p.id).map(|(b, _)| b.as_str());
                if hs.iter().any(|h| k.verify(&p.line, att, h)) {
                    signed.insert(p.id.clone());
                    continue;
                }
                // 이 키의 서명이 있는데 하나도 맞지 않음 = 변조. 믿음 플래그면 그대로 넣게 되므로 전체 실패,
                // 아니면 서명 없는 서버 줄처럼 건너뛰고 센다(push만 할 수 있는 쪽이 restore를 멈추지 못하게 — 검토 L1)
                if trust_server {
                    return Err(bad(&p.id, "서버 줄 서명이 맞지 않다(변조 의심)"));
                }
                rep.bad_sig += 1;
            }
        }
        // 믿지 않는 서버 줄을 빼고, 빠진 줄에 답한(re) 줄도 뺀다(가리킬 줄이 없으므로 — 사슬 끝까지)
        // 단, 대상 DB에 바이트까지 같은 줄이 이미 있으면 믿을 필요가 없다(RELAY-BRIDGE — 다리가 relay-live에 덧붙인 서버 줄과
        // 그 줄에 git 모드가 한 답이 버려지지 않게). 위조 줄은 DB의 줄과 같을 수 없다. 아래 반복에서 `same`으로 센다.
        let mut skip: std::collections::HashSet<String> = std::collections::HashSet::new();
        for p in parsed
            .iter()
            .filter(|p| p.server && !trust_server && !signed.contains(&p.id))
        {
            let have: Option<String> = self
                .conn
                .query_row("SELECT line FROM msg WHERE id = ?1", params![p.id], |r| {
                    r.get(0)
                })
                .ok();
            if have.as_deref() != Some(p.line.as_str()) {
                skip.insert(p.id.clone());
            }
        }
        loop {
            let more: Vec<String> = parsed
                .iter()
                .filter(|p| !skip.contains(&p.id))
                .filter(|p| p.re.as_ref().is_some_and(|r| skip.contains(r)))
                .map(|p| p.id.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            skip.extend(more);
        }
        rep.skipped_server = skip.len();
        // 격리한 줄에 re로 답한 줄도 뺀다(가리킬 줄이 없으므로 — 사슬 끝까지)
        let mut dropped: std::collections::HashSet<String> = bad_ids;
        loop {
            let more: Vec<String> = parsed
                .iter()
                .filter(|p| !skip.contains(&p.id) && !dropped.contains(&p.id))
                .filter(|p| {
                    p.re.as_ref()
                        .is_some_and(|r| skip.contains(r) || dropped.contains(r))
                })
                .map(|p| p.id.clone())
                .collect();
            if more.is_empty() {
                break;
            }
            for id in &more {
                quar(&mut rep, format!("{id}: 격리된 줄에 대한 답(사슬)"));
            }
            dropped.extend(more);
        }
        parsed.retain(|p| !skip.contains(&p.id) && !dropped.contains(&p.id));
        rep.verified = parsed.iter().filter(|p| signed.contains(&p.id)).count();
        // 시간순으로 넣는다(안정 정렬 — 같은 시각이면 파일 안 순서 그대로, 그래서 다시 내보내면 파일이 바이트까지 같다)
        parsed.sort_by_key(|p| p.ts);
        let tx = self.conn.transaction()?;
        // 답은 가리키는 줄이 먼저 들어간 뒤에 검사한다(같은 시각의 줄 순서에 기대지 않게): 가리키는 줄이 없으면 뒤로 미루고,
        // 더 진전이 없으면 옛 방식은 실패, 다리 모드는 격리. 답(ack·ans·done·block)은 남의 글·내가 받는 쪽인 글에만 —
        // 서버 re_missing·own_msg·not_recipient와 같게(검토 L). 옛 판정 그대로(out은 re가 있어도 묻지 않음 — 검토 M2).
        let mut pending: Vec<&Parsed> = parsed.iter().collect();
        loop {
            let mut next: Vec<&Parsed> = Vec::new();
            let mut progress = false;
            for p in pending {
                let have: Option<String> = tx
                    .query_row("SELECT line FROM msg WHERE id = ?1", params![p.id], |r| {
                        r.get(0)
                    })
                    .ok();
                if let Some(h) = have {
                    let mut conflict = h != p.line;
                    if !conflict {
                        if let Some((b, _)) = atts.get(&p.id) {
                            let hb: Option<String> = tx
                                .query_row(
                                    "SELECT body FROM att WHERE id = ?1",
                                    params![p.id],
                                    |r| r.get(0),
                                )
                                .ok();
                            conflict = hb.as_deref() != Some(b.as_str());
                        }
                    }
                    if conflict {
                        let e = bad(&p.id, "대상 DB에 같은 id의 다른 줄·첨부가 있다");
                        if lenient {
                            quar(&mut rep, e.msg);
                            progress = true;
                            continue;
                        }
                        return Err(e);
                    }
                    rep.same += 1;
                    progress = true;
                    continue;
                }
                if let Some(re) = &p.re {
                    let target: Option<(String, String)> = tx
                        .query_row(
                            "SELECT fr, to_list FROM msg WHERE id = ?1",
                            params![re],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .ok();
                    let Some((ofr, oto)) = target else {
                        next.push(p);
                        continue;
                    };
                    if rules::ANSWER_KINDS.contains(&p.k.as_str())
                        && (ofr == p.fr || !crate::db::is_recipient(&p.fr, p.role, &oto))
                    {
                        let e = bad(&p.id, "자기 글·받는 쪽이 아닌 글에 대한 답");
                        if lenient {
                            quar(&mut rep, e.msg);
                            progress = true;
                            continue;
                        }
                        return Err(e);
                    }
                }
                tx.execute(
                    "INSERT INTO msg(id, ts, fr, to_list, k, t, re, cid, chash, line) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, NULL, ?8)",
                    params![p.id, p.ts, p.fr, p.to, p.k, p.t, p.re, p.line],
                )?;
                tx.execute(
                    "INSERT INTO restored(id, ts) VALUES (?1, ?2)",
                    params![p.id, now],
                )?;
                rep.lines += 1;
                progress = true;
                if let Some((b, masked)) = atts.get(&p.id) {
                    tx.execute(
                        "INSERT INTO att(id, body, masked) VALUES (?1, ?2, ?3)",
                        params![p.id, b, masked],
                    )?;
                    rep.atts += 1;
                }
            }
            if next.is_empty() {
                break;
            }
            if !progress {
                for p in next {
                    let e = bad(&p.id, "re가 가리키는 줄이 없다");
                    if lenient {
                        quar(&mut rep, e.msg);
                    } else {
                        return Err(e);
                    }
                }
                break;
            }
            pending = next;
        }
        for (fr, ts) in &hb {
            tx.execute(
                "INSERT INTO watch_seen(name, ts) VALUES (?1, ?2)
                 ON CONFLICT(name) DO UPDATE SET ts = excluded.ts WHERE excluded.ts > watch_seen.ts",
                params![fr, ts],
            )?;
        }
        rep.hb = hb.len();
        tx.commit()?;
        Ok(rep)
    }
}
