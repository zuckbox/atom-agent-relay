//! 거부 규칙·권한표(설계(docs/concepts.md) 3·4절, 6-1절 "거부", 17절 R4).
//!
//! `tools/relay/relay`(git 모드)의 `secret_reason`·`check_text`·`check_refs`·`att_scan`·`may`와 **같은 규칙**이다
//! — 도구가 통과시킨 줄을 서버가 거부하거나 그 반대가 되지 않게 한다(오탐·미탐 표 시험이 둘 다 고정).
//! 오류 문구에는 값을 넣지 않는다(사유만).

use regex::Regex;
use std::sync::OnceLock;

/// 요약 칸 상한(바이트).
pub const MAX_S: usize = 400;
/// 첨부 상한(바이트).
pub const MAX_ATT: usize = 65536;
/// `ref` 개수 상한.
pub const MAX_REFS: usize = 8;
/// 받는 쪽 상한.
pub const MAX_TO: usize = 16;
/// 메시지 종류(설계 4절).
pub const KINDS: [&str; 12] = [
    "req", "rep", "ans", "ask", "note", "block", "ack", "done", "user", "out", "alarm", "idea",
];
/// 답 종류 — `re`가 가리키는 메시지를 닫거나 상태를 바꾼다.
pub const ANSWER_KINDS: [&str; 4] = ["ack", "ans", "done", "block"];

/// 참가자 역할(설계 3절, E443 — 토큰도 이 셋으로 나뉜다).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// 지휘(`A-main` 등 — 명부에 있다).
    Lead,
    /// 하위 에이전트(`<계정>-c-<짧은 이름>` — 이름 규칙으로).
    Sub,
    /// 서버 세션(`S-…` — 명부에 있다).
    Server,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Lead => "lead",
            Role::Sub => "sub",
            Role::Server => "server",
        }
    }
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "lead" => Some(Role::Lead),
            "sub" => Some(Role::Sub),
            "server" => Some(Role::Server),
            _ => None,
        }
    }
}

/// 권한표(설계 3절): 그 역할이 이 종류를 보낼 수 있는가.
pub fn may(role: Role, k: &str) -> bool {
    match role {
        Role::Lead => KINDS.contains(&k),
        Role::Sub => matches!(
            k,
            "idea" | "rep" | "ask" | "note" | "block" | "done" | "ack"
        ),
        Role::Server => matches!(k, "out" | "note" | "alarm" | "ack"),
    }
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    #[allow(clippy::expect_used)] // 고정 패턴 — 시험이 모두 컴파일한다
    cell.get_or_init(|| Regex::new(pat).expect("고정 정규식"))
}

macro_rules! rx {
    ($name:ident, $pat:expr) => {
        fn $name() -> &'static Regex {
            static C: OnceLock<Regex> = OnceLock::new();
            re(&C, $pat)
        }
    };
}

// 계정 = 대문자 한 글자(T 제외 — `acct_ok`), 이름 뒷부분은 영소문자로 시작(토론방 id `D-YYYYMMDD-NN`과 겹치지 않게 — E509).
// 하위는 서버 계정 S에 없다. 도구 `tools/relay/relay` NAME_RE·SUB_RE·`relay.awk` role()과 같은 규칙.
rx!(name_re, r"^[A-SU-Z]-[a-z][a-z0-9-]{0,31}$");
rx!(sub_re, r"^[A-RU-Z]-c-[a-z0-9][a-z0-9-]{0,23}$");
rx!(t_re, r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$");
rx!(date_re, r"^20[0-9]{2}-[0-9]{2}-[0-9]{2}$");
rx!(date_in_re, r"20[0-9]{2}-[0-9]{2}-[0-9]{2}");
rx!(cid_re, r"^[A-Za-z0-9-]{8,64}$");
rx!(id_re, r"^[A-Za-z0-9-]{1,80}$");
// 작업 ID(RELAY-WATCH ⑦ — 도구 WID_RE와 같은 꼴): 작업판·backlog ID
rx!(wid_re, r"^[A-Z][A-Z0-9]{0,15}(-[A-Za-z0-9]{1,16}){0,4}$");
// 비밀 모양(tools/relay/relay secret_reason과 같은 순서·같은 패턴)
rx!(
    gh_re,
    r"(gh[pousr]_[A-Za-z0-9]{16,}|github_pat_[A-Za-z0-9_]{16,})"
);
rx!(sk_re, r"sk-[A-Za-z0-9_-]{16,}");
rx!(aws_re, r"AKIA[0-9A-Z]{16}");
rx!(slack_re, r"xox[abposr]-[A-Za-z0-9-]{10,}");
rx!(gkey_re, r"AIza[0-9A-Za-z_-]{30,}");
rx!(jwt_re, r"eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}");
rx!(
    bearer_re,
    r"[Bb]earer[ \t\n\r\x0B\x0C]+[A-Za-z0-9._~+/=-]{12,}"
);
rx!(
    assign_re,
    r"([Pp]ass(word|wd)?|PASS(WORD)?|[Ss]ecret|SECRET|[Tt]oken|TOKEN|[Aa]pi[_-]?[Kk]ey|API[_-]?KEY)[ \t\n\r\x0B\x0C]*[:=][ \t\n\r\x0B\x0C]*[^ \t\n\r\x0B\x0C]{6,}"
);
rx!(session_re, r"session_[A-Za-z0-9]{8,}");
rx!(relay_tok_re, r"rly_[A-Za-z0-9]{16,}");
rx!(
    email_re,
    r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}"
);
rx!(hex_re, r"[0-9a-fA-F]{32,}");
rx!(b64_re, r"[A-Za-z0-9+/=_-]{32,}");
// 경로·식별자 조각(RELAY-LOW 오탐 — 도구 `ident_like`와 같은 표): 소문자·숫자 / 대문자·숫자 / 낙타 꼴(대문자 뒤 소문자·숫자 2자 이상씩)
// RELAY-FIX-2: 작업 ID 꼴(대문자·숫자 1~7자 뒤 짧은 소문자 꼬리 — `RX2h`·`RX2d1`)·낱말 하나 뒤 대문자 1~2자(`ProjX` — 숫자·혹 여럿 없음)도 조각으로 본다.
rx!(
    piece_re,
    r"^([a-z0-9]+|[A-Z0-9]+|[a-z0-9]*([A-Z][a-z0-9]{2,})+|[A-Z][a-z]{2,}[A-Z]{1,2}|[A-Z][A-Z0-9]{0,5}[0-9][a-z][a-z0-9]{0,2})$"
);
// 퍼센트 인코딩 한 글자(`%EB`) — base64 검사 전에 구분자 `___`로 바꾼다(RELAY-FIX-2: `%20Results`의 `20`이 다음 조각에 붙지 않게).
rx!(pct_re, r"%[0-9A-Fa-f]{2}");
rx!(acc_no_re, r"[0-9]{10}-[0-9]{2}-[0-9]{6}");
rx!(our_id_re, r"[A-Za-z0-9]-20[0-9]{6}-[0-9]{2,4}(-g)?");
rx!(
    date_word_re,
    r"(^|[^0-9])(20[0-9]{2}-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01]))([^0-9]|$)"
);
rx!(dash_digits_re, r"[0-9]+(-[0-9]+)+");
rx!(
    name_only_re,
    r"([Pp]ass(word|wd)?|PASS(WORD)?|[Ss]ecret|SECRET|[Tt]oken|TOKEN|[Aa]pi[_-]?[Kk]ey|API[_-]?KEY|[Pp]rivate[_-]?[Kk]ey)[ \t\n\r\x0B\x0C]*[:=][ \t\n\r\x0B\x0C]*$"
);
rx!(ref_ok_re, r#"^[^ \t\n\r\x0B\x0C\x00-\x1F\x7F,"\\]+$"#);
rx!(ref_sha_re, r"^sha:[0-9a-f]{7,64}$");
rx!(ref_acc_re, r"^acc:[0-9]{10}-[0-9]{2}-[0-9]{6}$");

/// 주제 id 머리글자라 계정으로 쓰지 않는 글자(`T-main` 이름이 주제 `T-main`과 같은 모양이 되지 않게 — E509).
pub const RESERVED_ACCT: char = 'T';
/// 서버 전용 계정(서버 토큰·`S-…` 이름만).
pub const SERVER_ACCT: char = 'S';

/// 계정 글자(RELAY-ACCOUNTS, E509): 대문자 한 글자 A~Z, `T`만 비워 둔다. `S`는 서버 전용.
pub fn acct_ok(c: char) -> bool {
    c.is_ascii_uppercase() && c != RESERVED_ACCT
}
/// 글 한 글자 계정(`"D"` → `'D'`) — 두 글자·소문자·`T`는 없음.
pub fn acct_of_str(s: &str) -> Option<char> {
    let mut it = s.chars();
    match (it.next(), it.next()) {
        (Some(c), None) if acct_ok(c) => Some(c),
        _ => None,
    }
}
/// 계정 지휘 전체 받는 쪽(`D-*`)이면 그 계정.
pub fn acct_broadcast(x: &str) -> Option<char> {
    x.strip_suffix("-*").and_then(acct_of_str)
}
/// 계정 파일 이름(`D.jsonl` — `msgs/`·`sig/` 배치)이면 그 계정.
pub fn acct_file(fname: &str) -> Option<char> {
    fname.strip_suffix(".jsonl").and_then(acct_of_str)
}

/// 참가자 이름 형식(`A-main`·`C-c-x8b`·`S-server`·`D-main`).
pub fn name_ok(n: &str) -> bool {
    name_re().is_match(n)
}
/// 하위 이름(`<계정>-c-…`).
pub fn is_sub_name(n: &str) -> bool {
    sub_re().is_match(n)
}
/// 주제(`t`) 형식.
pub fn t_ok(t: &str) -> bool {
    t_re().is_match(t) && secret_reason(t).is_none()
}
/// 기한 형식(YYYY-MM-DD).
pub fn date_ok(d: &str) -> bool {
    date_re().is_match(d)
}
/// 글 안에 날짜가 있는가(`user`는 원문 날짜 필수 — 설계 3절 2).
pub fn has_date(s: &str) -> bool {
    date_in_re().is_match(s)
}
/// 재전송 열쇠(`cid`) 형식.
pub fn cid_ok(c: &str) -> bool {
    cid_re().is_match(c)
}
/// 메시지 id 형식(경로 인자).
pub fn id_ok(c: &str) -> bool {
    id_re().is_match(c)
}
/// 작업 ID 형식(`RELAY-WATCH-1`·`E413`·`RX-2h` — 도구 `WID_RE`와 같음). `ref`의 `w:<ID>`로 단다.
pub fn wid_ok(w: &str) -> bool {
    wid_re().is_match(w)
}
/// 이 종류·re 조합이 "답"(받는 쪽만 보낼 수 있고, 보낸 쪽 수신함에서 그 메시지를 닫는다)인가.
/// ack·ans·done·block + 서버의 결과 `out`(re가 있을 때 — 서버는 ans를 못 보낸다, RELAY-WATCH ⑪·2단계).
pub fn is_answer(k: &str, has_re: bool) -> bool {
    ANSWER_KINDS.contains(&k) || (k == "out" && has_re)
}

/// 비밀·개인정보 모양이면 사유(값은 돌려주지 않는다). 도구 `secret_reason`과 같은 규칙 + Relay 토큰 자체(`rly_`).
/// 긴 덩이가 경로·snake/kebab 식별자 모양인가(RELAY-LOW — `docs/tickets/AUDIT-MANUAL-2026-11-29`·`manual_e2e_broker` 같은
/// 정상 글의 base64 오탐을 뺀다): 구분자(`/ _ - + =`)로 **두 조각 이상**이고 조각마다 대소문자가 한 꼴(소문자·숫자 / 대문자·숫자 /
/// 낙타 꼴)이면 식별자로 본다. 무작위 base64는 조각 안에 대소문자가 섞여 그대로 거부된다(AWS 비밀 키 꼴 포함 — 시험 표).
/// 대소문자 섞인 조각이 둘 이상이면서 숫자가 있으면 단어를 이은 비밀번호로 보고 예외에서 뺀다.
/// 받아들인 남은 위험: 조각마다 한 꼴로 일부러 만든 값(`abcd1234/EFGH5678/…`)·조각이 우연히 낙타 꼴인 무작위 토큰(드묾)·
/// 경로 모양으로 일부러 짠 단어 비밀번호(소문자 낱말 칸이 반 이상인 3칸 이상 경로 — `broker/prod/Correct/Horse/Battery/2024/x`)는 통과한다(설계 6-1절).
pub fn ident_like(r: &str) -> bool {
    let (mut n, mut mixed, mut digit) = (0, 0, false);
    // 경로 판정(RELAY-FIX-2 검토 M-1): `/` 조각(경로 칸)마다 첫 조각이 소문자로 시작하는 칸·대문자로 시작하는 칸을 센다
    let (mut nseg, mut lseg, mut useg, mut first_ok, mut seg_pw) = (0, 0, 0, false, false);
    for seg in r.split('/') {
        let (mut j, mut smixed, mut sdigit) = (0, 0, false);
        for p in seg.split(['_', '-', '+', '=']).filter(|p| !p.is_empty()) {
            if !piece_re().is_match(p) {
                return false;
            }
            n += 1;
            let up = p.bytes().any(|b| b.is_ascii_uppercase());
            if up && p.bytes().any(|b| b.is_ascii_lowercase()) {
                mixed += 1;
                smixed += 1;
            }
            if p.bytes().any(|b| b.is_ascii_digit()) {
                digit = true;
                // 첫 조각은 숫자만으로 된 조각(`27-Earnings`)일 때만 빼고, 글자 섞인 조각(`Correct2024`)은 센다(검토 M-1')
                sdigit |= j > 0 || p.bytes().any(|b| b.is_ascii_alphabetic());
            }
            if j == 0 {
                match p.as_bytes()[0] {
                    b'a'..=b'z' => lseg += 1,
                    b'A'..=b'Z' => useg += 1,
                    _ => {}
                }
                if nseg == 0 {
                    first_ok = p.len() >= 2
                        && p.as_bytes()[0].is_ascii_lowercase()
                        && p.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
                }
            }
            j += 1;
        }
        if j > 0 {
            nseg += 1;
        }
        // 한 칸 안에서 대소문자 섞인 조각 둘 이상 + 숫자(숫자만인 첫 조각 빼고) = 단어 비밀번호(`Correct-Horse-2024`·`Correct2024-Horse`)
        seg_pw |= smixed >= 2 && sdigit;
    }
    // 단어를 이은 비밀번호(`Correct-Horse-Battery-2024`·`MySecretPass2024/ProdBroker`)는 식별자로 보지 않는다:
    // 대소문자 섞인 조각 둘 이상 + 숫자 = 거부 쪽(재검토 L-d). 다만 경로·주소(`docs/…/ProjX-Lab/RX2d1-plan`·
    // `com/RssFeed/orgclass/1/feedTitle/GlobeNewswire`)는 예외 — 경로 칸 셋 이상, 첫 칸이 소문자 낱말(2자 이상),
    // 소문자로 시작하는 칸이 대문자로 시작하는 칸보다 적지 않고, 단어 비밀번호 꼴 칸이 없을 때만(RELAY-FIX-2 검토 M-1).
    let path = nseg >= 3 && first_ok && lseg >= useg && !seg_pw;
    n >= 2 && !(mixed >= 2 && digit && !path)
}

pub fn secret_reason(s: &str) -> Option<&'static str> {
    if s.contains("-----BEGIN") {
        return Some("PEM 키");
    }
    if gh_re().is_match(s) {
        return Some("GitHub 토큰");
    }
    if sk_re().is_match(s) {
        return Some("API 키");
    }
    if aws_re().is_match(s) {
        return Some("AWS 키");
    }
    if slack_re().is_match(s) {
        return Some("Slack 토큰");
    }
    if gkey_re().is_match(s) {
        return Some("Google 키");
    }
    if jwt_re().is_match(s) {
        return Some("JWT");
    }
    if bearer_re().is_match(s) {
        return Some("Bearer 토큰");
    }
    if assign_re().is_match(s) {
        return Some("비밀 대입(이름=값)");
    }
    if session_re().is_match(s) {
        return Some("세션 ID");
    }
    if relay_tok_re().is_match(s) {
        return Some("Relay 토큰");
    }
    if email_re().is_match(s) {
        return Some("이메일");
    }
    // 긴 16진: 커밋 sha(40)·sha256(64)은 허용, 그 밖의 32자 이상은 키로 본다(17절 R4). 허용한 덩이는 지우고 다음 검사.
    let mut x = s.to_string();
    for m in hex_re().find_iter(s) {
        let n = m.as_str().len();
        if n != 40 && n != 64 {
            return Some("긴 16진");
        }
    }
    for m in hex_re().find_iter(s) {
        x = x.replace(m.as_str(), " ");
    }
    // `%XX`는 길이가 같은 `___`로 바꿔 자리를 맞춘다 — 숫자 판정은 원래 글자로(검토 L-2: `%41AbCd…`의 숫자),
    // 대소문자는 바꾼 글로(`%EB`의 대문자가 한글 검색어 주소를 걸지 않게)
    let y = pct_re().replace_all(&x, "___").into_owned();
    for m in b64_re().find_iter(&y) {
        let r = m.as_str();
        if ident_like(r) {
            continue;
        }
        let o = x.get(m.start()..m.end()).unwrap_or(r);
        if r.bytes().any(|b| b.is_ascii_uppercase())
            && r.bytes().any(|b| b.is_ascii_lowercase())
            && o.bytes().any(|b| b.is_ascii_digit())
        {
            return Some("긴 무작위 문자열(base64)");
        }
    }
    // 계좌번호 모양(17절 R4 — 하이픈 꼴만): SEC 접수번호·우리 id·날짜를 지운 뒤 하이픈으로 묶인 숫자 합이 8자 이상이면 거부.
    let mut x = acc_no_re().replace_all(s, " ").into_owned();
    x = our_id_re().replace_all(&x, " ").into_owned();
    while let Some(c) = date_word_re().captures(&x) {
        let d = c.get(2).map(|m| m.as_str().to_string()).unwrap_or_default();
        if d.is_empty() {
            break;
        }
        x = x.replace(&d, " ");
    }
    for m in dash_digits_re().find_iter(&x) {
        if m.as_str().bytes().filter(|b| b.is_ascii_digit()).count() >= 8 {
            return Some("계좌번호 모양(하이픈 숫자 8자 이상)");
        }
    }
    None
}

/// 규칙 위반(사유 코드 + 값 없는 문구).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleErr {
    pub code: &'static str,
    pub msg: String,
}

pub(crate) fn rerr(code: &'static str, msg: impl Into<String>) -> RuleErr {
    RuleErr {
        code,
        msg: msg.into(),
    }
}

/// 표시를 속일 수 있는 글자: C0 제어(줄바꿈·탭 제외 — CR도 금지), DEL, C1(U+0080~009F, NEL 포함),
/// 줄·문단 구분(U+2028·2029), 방향 제어(U+061C·200E·200F·202A~202E·2066~2069), 폭 없는 글자(U+200B·FEFF). 도구 `check_text`와 같은 표(검토 M1).
pub fn is_spoof_char(c: char) -> bool {
    matches!(c as u32,
        0x00..=0x08 | 0x0b..=0x0d | 0x0e..=0x1f | 0x7f | 0x80..=0x9f | 0x2028 | 0x2029
        | 0x061c | 0x200b | 0xfeff | 0x200e | 0x200f | 0x202a..=0x202e | 0x2066..=0x2069)
}

fn has_ctrl(s: &str) -> bool {
    s.chars().any(is_spoof_char)
}

/// 글 검사: 빈 글(허용 안 하면)·상한·제어 문자·비밀 모양.
pub fn check_text(what: &str, s: &str, max: usize, allow_empty: bool) -> Result<(), RuleErr> {
    if s.is_empty() && !allow_empty {
        return Err(rerr("empty", format!("{what}: 비어 있다")));
    }
    if s.len() > max {
        return Err(rerr(
            "too_long",
            format!(
                "{what}: {}바이트 > 상한 {max}바이트 — 긴 내용은 저장소 문서·첨부에 두고 위치만(설계 4·7절)",
                s.len()
            ),
        ));
    }
    if has_ctrl(s) {
        return Err(rerr(
            "control_char",
            format!("{what}: 제어 문자(CR·방향 제어 포함)"),
        ));
    }
    if let Some(r) = secret_reason(s) {
        return Err(rerr(
            "secret",
            format!("{what}: 비밀·개인정보 모양({r}) — 비밀은 채널에 넣지 않는다(설계 12·16절)"),
        ));
    }
    Ok(())
}

/// `ref` 한 칸 검사(설계 6-1절 — `sha:`·`acc:`는 예외).
pub fn check_ref(x: &str) -> Result<(), RuleErr> {
    if x.is_empty() {
        return Err(rerr("bad_ref", "ref: 빈 칸"));
    }
    if x.len() > 200 {
        return Err(rerr("bad_ref", "ref: 200바이트 넘음"));
    }
    if !ref_ok_re().is_match(x) {
        return Err(rerr("bad_ref", "ref: 공백·제어 문자·쉼표·따옴표 금지"));
    }
    if ref_sha_re().is_match(x) || ref_acc_re().is_match(x) {
        return Ok(());
    }
    if let Some(r) = secret_reason(x) {
        return Err(rerr("secret", format!("ref: 비밀·개인정보 모양({r})")));
    }
    Ok(())
}

/// 첨부 가림(도구 `att_scan`과 같은 규칙): 제어 문자 지움, PEM 블록 전체·비밀 모양 줄·`password:` 다음 줄을 `[가림]`으로.
/// 돌려주는 값: (본문 — 줄마다 `\n`으로 끝남, 가린 줄 수, 줄 수).
pub fn mask_attachment(body: &str) -> (String, usize, usize) {
    let mut out = String::with_capacity(body.len());
    let (mut masked, mut lines) = (0usize, 0usize);
    let (mut inpem, mut nextmask) = (false, false);
    let mut parts: Vec<&str> = body.split('\n').collect();
    if body.ends_with('\n') || body.is_empty() {
        parts.pop();
    }
    for raw in parts {
        lines += 1;
        let l: String = raw.chars().filter(|c| !is_spoof_char(*c)).collect();
        let mut hide = nextmask;
        nextmask = false;
        if l.contains("-----BEGIN") {
            inpem = true;
        }
        if inpem {
            hide = true;
            if l.contains("-----END") {
                inpem = false;
            }
        }
        if name_only_re().is_match(&l) {
            hide = true;
            nextmask = true;
        }
        if hide || secret_reason(&l).is_some() {
            out.push_str("[가림]");
            masked += 1;
        } else {
            out.push_str(&l);
        }
        out.push('\n');
    }
    (out, masked, lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regexes_compile() {
        for f in [
            name_re,
            sub_re,
            t_re,
            date_re,
            date_in_re,
            cid_re,
            id_re,
            gh_re,
            sk_re,
            aws_re,
            slack_re,
            gkey_re,
            jwt_re,
            bearer_re,
            assign_re,
            session_re,
            relay_tok_re,
            email_re,
            hex_re,
            b64_re,
            piece_re,
            pct_re,
            acc_no_re,
            our_id_re,
            date_word_re,
            dash_digits_re,
            name_only_re,
            ref_ok_re,
            ref_sha_re,
            ref_acc_re,
        ] {
            let _ = f();
        }
    }

    #[test]
    fn permission_table() {
        for k in ["req", "user", "ans", "out", "alarm"] {
            assert!(!may(Role::Sub, k), "하위는 {k} 못 보냄");
        }
        for k in ["idea", "rep", "ask", "note", "block", "done", "ack"] {
            assert!(may(Role::Sub, k));
        }
        assert!(may(Role::Lead, "req") && may(Role::Lead, "user"));
        assert!(!may(Role::Server, "req") && may(Role::Server, "out"));
        assert!(!may(Role::Lead, "zzz"));
    }
}
