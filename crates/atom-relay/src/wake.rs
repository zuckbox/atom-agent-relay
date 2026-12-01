//! 깨우기(설계(docs/concepts.md) R3 → 감시 방식, AB3a-3): 사이트 모드 `relay watch`가 쓰는 장기 폴링 `GET /relay/v1/wait`.
//!
//! - 커서 = `msg.seq`(추가 전용 표의 자동 증가 열쇠). 받는 쪽은 "커서 뒤에 나에게 온 줄이 있나"만 묻는다 —
//!   줄 내용은 주지 않는다(내용은 언제나 `inbox`로, 본 위치 기록이 중복을 막는다).
//! - 커서가 지금 최대보다 크면(DB를 restore로 되살림 등) "있음"으로 답해 클라이언트가 inbox를 다시 보고 커서를 고친다.
//! - 감시 시각(RELAY-WATCH 2단계 — git 모드 `hb/`의 서버 몫): 인증된 `/wait`마다 이름별 마지막 시각을 `watch_seen`에
//!   남긴다(더 큰 값만). `GET /relay/v1/hb`가 보이고, 도구 `relay hb`·`send` 경고가 쓴다. restore는 백업의 `hb/`로 되살린다.

use crate::db::{is_recipient, RelayDb, RelayErr};
use crate::rules::Role;
use rusqlite::params;

/// 장기 폴링이 한 번에 훑는 줄 수 상한.
pub const WAKE_SCAN_MAX: i64 = 2_000;
/// 감시 시각 목록 상한(이름 수).
pub const WATCH_LIST_MAX: i64 = 1_000;

impl RelayDb {
    /// 지금 가장 큰 메시지 순번(없으면 0).
    pub fn max_seq(&self) -> Result<i64, RelayErr> {
        Ok(self
            .conn
            .query_row("SELECT COALESCE(MAX(seq), 0) FROM msg", [], |r| r.get(0))?)
    }

    /// `after` 뒤에 `me`(역할 `role`)에게 온 줄(내 글·ack 제외)이 있는가. 커서가 최대보다 크면 참(재연결).
    pub fn has_new_for(&self, me: &str, role: Role, after: i64) -> Result<bool, RelayErr> {
        let top = self.max_seq()?;
        // 커서가 너무 오래됐으면 표를 훑지 않고 "있음"(클라이언트가 inbox를 보고 커서를 고친다 — 전역 잠금을 오래 쥐지 않게, 검토 L)
        if after > top || top - after > WAKE_SCAN_MAX {
            return Ok(true);
        }
        let mut st = self.conn.prepare(
            "SELECT to_list FROM msg WHERE seq > ?1 AND fr <> ?2 AND k <> 'ack' ORDER BY seq",
        )?;
        let rows = st.query_map(params![after, me], |r| r.get::<_, String>(0))?;
        for to in rows {
            if is_recipient(me, role, &to?) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// 감시 시각 남기기(이름별 — 더 큰 값만, 시각이 뒤로 가지 않게). **명부 이름(지휘·서버)만** — 하위 이름은
    /// 꼴만 맞으면 무엇이든 만들 수 있어 표를 끝없이 키우고 `/hb` 목록을 밀어낼 수 있다(검토 M1). 명부에 없으면 아무것도 안 함.
    pub fn note_watch(&self, me: &str, now: i64) -> Result<(), RelayErr> {
        self.conn.execute(
            "INSERT INTO watch_seen(name, ts) SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM roster WHERE name = ?1)
             ON CONFLICT(name) DO UPDATE SET ts = excluded.ts WHERE excluded.ts > watch_seen.ts",
            params![me, now],
        )?;
        Ok(())
    }

    /// 이름별 마지막 감시 시각(명부 이름만 — 명부와 이어 붙여 다른 길로 들어간 이름도 보이지 않게, 이름순, 최대 `WATCH_LIST_MAX`개).
    pub fn watch_seen(&self) -> Result<Vec<(String, i64)>, RelayErr> {
        let mut st = self
            .conn
            .prepare("SELECT w.name, w.ts FROM watch_seen w JOIN roster r ON r.name = w.name ORDER BY w.name LIMIT ?1")?;
        let v = st
            .query_map(params![WATCH_LIST_MAX], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<(String, i64)>, _>>()?;
        Ok(v)
    }
}
