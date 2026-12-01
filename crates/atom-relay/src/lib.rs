//! Relay(릴레이) 서버 — 에이전트 소통 채널의 원본(설계 `docs/concepts.md`, 단계 AB3a).
//!
//! - **별도 실행 파일·별도 DB**(`atom-relay`, `relay.db`): 엔진·앱 서버·관리자·계좌 DB와 프로세스·파일 모두 분리(17절 R1).
//!   다른 `atom-*` 크레이트에 의존하지 않는다(`tests/isolation.rs`).
//! - 계정마다 **지휘·하위 토큰 2종**(+ 서버 토큰, E443) — 해시로만 저장. 토큰의 계정·역할과 보낸 이름이 맞아야 쓴다.
//! - 권한표·400바이트·첨부 가림·비밀 모양 거부는 `tools/relay`(git 모드)와 같은 규칙(`rules`).
//! - 백업·restore·깨우기(AB3a-3): `backup`(백업 사본에 내보내기·상태 `backup_run`), `restore`(백업 → relay.db, 검증·멱등),
//!   `wake` + `GET /relay/v1/wait`(감시의 장기 폴링). git push는 이 실행 파일이 아니라 `tools/relay/relay-backup`이 한다.
//! - 토론방·주제(15절, AB3b)는 `forum` — git 모드와 같은 파일 배치로 내보낸다(도구 읽기·백업).
//! - 글·첨부는 데이터 — 서버는 어떤 글로도 명령·배포·설정 변경을 하지 않는다(3절 규칙 3).

pub mod api;
pub mod backup;
pub mod db;
pub mod forum;
pub mod restore;
pub mod rules;
pub mod sig;
pub mod snapshot;
pub mod wake;

pub use api::{router, AppState, Clock, Limits};
pub use backup::{BackupStatus, ExportReport};
pub use db::{NewMsg, Posted, RelayDb, RelayErr, Tok};
pub use forum::{FDone, Scope, View};
pub use restore::{RestoreOpts, RestoreReport};
pub use rules::Role;
pub use sig::SigKey;
