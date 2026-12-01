//! 백업 서버 줄 서명(RELAY-BK-SIG — 설계(docs/concepts.md) "백업 서명").
//!
//! 공유 `relay` 브랜치는 push할 수 있는 누구나 줄을 쓸 수 있다. 그래서 `-g` 없는(서버가 인증해 쓴) 줄은 그동안
//! 운영자가 `--trust-server-lines`로 "이 저장소는 서버 키만 쓴다"를 확인했을 때만 되살렸다(AB3a-3 3차 검토 M — 받아들인 위험).
//! 이 모듈은 그 위험을 닫는다: 내보내기가 서버 줄마다 **서버 비밀 키 HMAC-SHA256**을 곁 파일
//! `sig/<KST 날짜>/<계정>.jsonl`(`{"id","kid","h"}`)에 쓰고, restore가 같은 키로 검증한다. 키가 없는 쪽(브랜치에 push만
//! 할 수 있는 사람)은 서명을 만들 수 없다.
//!
//! - 키: 32바이트 무작위, 16진 64자 한 줄 파일(`atom-relay backup key new --out` — 새 파일·0600, 화면에 찍지 않음).
//!   `relay.db`와 따로 둔다(relay.db를 잃었을 때 restore가 써야 하므로). 그룹·남이 읽을 수 있는 키 파일은 거부한다.
//! - `kid` = sha256("relay-kit-bk-kid-v1\0" ‖ 키) 앞 12자(어느 키인지 — 키를 드러내지 않음).
//! - 서명 입력 = "relay-kit-bk-v1\0" ‖ 줄(정규 꼴) ‖ "\0" ‖ (첨부 있음 "1" ‖ sha256(첨부) 16진 | 없음 "0").
//!   줄은 id·시각·보낸 이름까지 담으므로 서명을 다른 줄에 옮겨 쓸 수 없고, 첨부도 바꿔 끼울 수 없다.
//! - 비교는 상수 시간(`Mac::verify_slice`).

use crate::db::RelayErr;
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

type HmacSha256 = Hmac<Sha256>;

const KID_DOMAIN: &[u8] = b"relay-kit-bk-kid-v1\0";
const MAC_DOMAIN: &[u8] = b"relay-kit-bk-v1\0";
/// 키 파일 상한(16진 64자 + 줄바꿈 여유).
const KEY_FILE_MAX: u64 = 256;

/// 백업 서명 키(평문은 이 구조체 안에만 — Debug로 찍지 않는다).
pub struct SigKey {
    key: [u8; 32],
    kid: String,
}

impl std::fmt::Debug for SigKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SigKey(kid {})", self.kid)
    }
}

/// 곁 파일 한 줄(모르는 열쇠 거부).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SigLine {
    pub id: String,
    pub kid: String,
    pub h: String,
}

fn e_key(msg: &str) -> RelayErr {
    RelayErr::new(400, "sig_key", format!("{msg}(값 숨김)"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

impl SigKey {
    fn from_bytes(key: [u8; 32]) -> SigKey {
        let mut d = Sha256::new();
        d.update(KID_DOMAIN);
        d.update(key);
        let kid = hex(&d.finalize())[..12].to_string();
        SigKey { key, kid }
    }

    /// 새 키와 그 16진 평문(파일에만 쓴다).
    pub fn generate() -> Result<(SigKey, String), RelayErr> {
        let mut k = [0u8; 32];
        getrandom::getrandom(&mut k)
            .map_err(|_| RelayErr::new(500, "rand", "난수를 얻을 수 없다"))?;
        Ok((SigKey::from_bytes(k), hex(&k)))
    }

    /// 16진 64자(소문자)에서.
    pub fn from_hex(s: &str) -> Result<SigKey, RelayErr> {
        unhex32(s.trim_end_matches('\n'))
            .map(SigKey::from_bytes)
            .ok_or_else(|| e_key("서명 키는 16진 소문자 64자"))
    }

    /// 키 파일에서(심볼릭 링크·일반 파일 아님·그룹/남 읽기 권한·형식 거부).
    pub fn load(path: &Path) -> Result<SigKey, RelayErr> {
        let m = std::fs::symlink_metadata(path).map_err(|_| e_key("서명 키 파일이 없다"))?;
        if !m.is_file() {
            return Err(e_key("서명 키가 일반 파일이 아니다(심볼릭 링크 거부)"));
        }
        if m.len() > KEY_FILE_MAX {
            return Err(e_key("서명 키 파일이 너무 크다"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if m.permissions().mode() & 0o077 != 0 {
                return Err(e_key("서명 키 파일을 그룹·남이 읽을 수 있다(chmod 600)"));
            }
        }
        let s = std::fs::read_to_string(path).map_err(|_| e_key("서명 키 파일을 읽을 수 없다"))?;
        SigKey::from_hex(&s)
    }

    /// 키 식별자(12자 16진).
    pub fn kid(&self) -> &str {
        &self.kid
    }

    fn mac_for(&self, line: &str, att: Option<&str>) -> HmacSha256 {
        let mut m = HmacSha256::new_from_slice(&self.key).unwrap_or_else(|_| unreachable!());
        m.update(MAC_DOMAIN);
        m.update(line.as_bytes());
        m.update(b"\0");
        match att {
            Some(b) => {
                m.update(b"1");
                m.update(hex(&Sha256::digest(b.as_bytes())).as_bytes());
            }
            None => m.update(b"0"),
        }
        m
    }

    /// 줄(정규 꼴)·첨부의 서명(16진 64자).
    pub fn sign(&self, line: &str, att: Option<&str>) -> String {
        hex(&self.mac_for(line, att).finalize().into_bytes())
    }

    /// 서명 검증(상수 시간). 형식이 틀린 서명은 거짓.
    pub fn verify(&self, line: &str, att: Option<&str>, h: &str) -> bool {
        let Some(want) = unhex32(h) else {
            return false;
        };
        self.mac_for(line, att).verify_slice(&want).is_ok()
    }

    /// 곁 파일 한 줄(정규 꼴 JSON).
    pub fn sig_line(&self, id: &str, line: &str, att: Option<&str>) -> SigLine {
        SigLine {
            id: id.to_string(),
            kid: self.kid.clone(),
            h: self.sign(line, att),
        }
    }
}

/// 키 파일을 새로 만든다(이미 있으면 거부, 0600). 키 식별자를 돌려준다 — 평문은 찍지 않는다.
pub fn write_new_key(path: &Path) -> Result<String, RelayErr> {
    use std::io::Write;
    let (k, h) = SigKey::generate()?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o
        .open(path)
        .map_err(|_| e_key("서명 키 파일을 새로 만들 수 없다(이미 있으면 덮어쓰지 않는다)"))?;
    f.write_all(h.as_bytes())
        .and_then(|_| f.write_all(b"\n"))
        .map_err(|_| e_key("서명 키 파일을 쓸 수 없다"))?;
    Ok(k.kid)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn sign_verify_binds_line_and_attachment() {
        let k = SigKey::from_hex(&"ab".repeat(32)).unwrap();
        let h = k.sign("{\"id\":\"x\"}", None);
        assert!(k.verify("{\"id\":\"x\"}", None, &h));
        assert!(!k.verify("{\"id\":\"y\"}", None, &h), "다른 줄");
        assert!(!k.verify("{\"id\":\"x\"}", Some(""), &h), "첨부 유무");
        let ha = k.sign("l", Some("본문"));
        assert!(k.verify("l", Some("본문"), &ha));
        assert!(!k.verify("l", Some("본문2"), &ha), "첨부 바꿔 끼움");
        assert!(
            !k.verify("l", Some("본문"), &ha.to_uppercase()),
            "정규 꼴만"
        );
        assert!(!k.verify("l", Some("본문"), "zz"), "형식");
        let k2 = SigKey::from_hex(&"cd".repeat(32)).unwrap();
        assert!(!k2.verify("l", Some("본문"), &ha), "다른 키");
        assert_ne!(k.kid(), k2.kid());
        assert_eq!(k.kid().len(), 12);
        assert!(!format!("{k:?}").contains("abab"), "Debug에 키 없음");
        assert!(SigKey::from_hex(&"AB".repeat(32)).is_err());
        assert!(SigKey::from_hex("ab").is_err());
    }
}
