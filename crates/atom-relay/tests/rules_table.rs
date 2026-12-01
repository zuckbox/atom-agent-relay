//! 오탐·미탐 표(설계 17절 R4) — `tools/relay/test/relay-test.sh` 4절과 **같은 표**. 서버와 도구가 같은 글을 같게 판정한다.
//! 한쪽 표를 고치면 다른 쪽도 고친다.
#![allow(clippy::unwrap_used)]

use atom_relay::rules::{check_ref, check_text, mask_attachment, secret_reason, MAX_S};

const SECRETS: &[&str] = &[
    "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.sig",
    "Authorization: Bearer abcdef0123456789xyz",
    "password=hunter2hunter2",
    "TOKEN: s3cr3t-value-here",
    "세션 session_Zq7Xk2Vm9Lp4Rt6Yw1Bn3",
    "연락 someone@example.com",
    "해시 0123456789abcdef0123456789abcdef",
    "값 Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MEFCQ0RFRkdI",
    "계좌 5012-3456-11",
    "계좌 5012-3456",
    "전화 010-1234-5678",
    "계좌 12345678-01",
    "계좌 3333-12-3456789",
    "키 0123456789abcdef0123456789abcdef0123",
    "키 0123456789abcdef0123456789abcdef01234567ab",
    "토큰 rly_0123456789abcdefABCD",
    "-----BEGIN OPENSSH PRIVATE KEY-----",
    "ghp_0123456789abcdefghijABCDEFGHIJ",
    "github_pat_0123456789abcdef_ABCDEF",
    "sk-ant-0123456789abcdefABCD",
    "AKIA0123456789ABCDEF",
    "xoxb-0123456789-abcdef",
    "AIzaSyA0123456789abcdefghijABCDEFGHIJK",
    // RELAY-LOW: 경로·식별자 예외를 넣은 뒤에도 거부(조각 안에 대소문자 섞임 — AWS 비밀 키 꼴·구분자 낀 base64·세션 ID)
    "AWS wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
    "값 Zm9v-YmFy_YmF6cXV4-MTIzNDU2Nzg5MEFC",
    "키 SGVsbG8vV29ybGQ/IFRoaXMgaXMgYSBzZWNyZXQ",
    "세션 docs/session_Zq7Xk2Vm9Lp4Rt6Yw1Bn3_x",
    "비번 Correct-Horse-Battery-Staple-2024-Purple",
    "비번 MySuperSecretPassword2024/ProdBroker",
    // RELAY-FIX-2: 경로·주소 예외를 넓힌 뒤에도 거부(첫 조각 대소문자 섞임·조각이 base64·퍼센트 인코딩 사이 토큰)
    "비번 Correct/Horse/Battery/Staple/2024",
    "주소 https://x.example/cb?code=Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MEFCQ0RFRkdI",
    "인코딩 q=AbcDef12%2BGhiJkl34%2FMnoPqr56Stu78VwxYz90",
    "경로 속 키 docs/a/Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MEFC.md",
    "키 RX2h/RX2d1/ProjX/Zm9vYmFyYmF6cXV4MTIz",
    "주소 https://api.example/v1?token=abcd1234efgh",
    // RELAY-FIX-2 독립 검토 M-1: 경로 예외를 소문자 접두·`/`로 켜던 단어 비밀번호(main 거부 → 첫 판 통과) · L-2 퍼센트 인코딩이 숫자를 지우던 토큰
    "비번 a/Correct-Horse-Battery-Staple-2024-Purple",
    "비번 broker/Correct-Horse-Battery-Staple-2024",
    "비번 prod/Broker/Trading/Password/2024/Spring",
    "비번 foo/PassWord2024Broker/SecretHouse2025",
    "비번 x/Summer2024Broker/Winter2025Trading/Key",
    "비번 secret/Broker2024ProdAccountPasswordAB",
    "비번 docs/RX2h/RX2d1/ProjX/Broker2024PasswordX",
    "비번 docs/Abc1Def2Ghi3/Jkl4Mno5Pqr6/Stu7Vwx8Yz90",
    "값 q=%41AbCdEfGhIjKlMnOpQrStUvWxYzAbCdEfGh",
    // 검토 M-1': 첫 낱말에 숫자를 붙인 한 칸 단어 비밀번호
    "비번 ab/cd/Correct2024-Horse-Battery-Staple",
    "비번 broker/prod/Correct2024-Horse-Battery-Purple",
    "비번 ab/cd/Summer2024-Broker/Winter-Trading",
    "비번 docs/x/ProjX-Lab/Broker2024-PasswordAB",
];

const ALLOWED: &[&str] = &[
    "A-main-20261129-0001-g 답 · 2026-11-30 · pr:1806 · sha 1b0f575 · docs/concepts.md · D-20261129-01-g",
    "A-main-20261129-0001 서버 id(접미 없음)",
    "커밋 0123456789abcdef0123456789abcdef01234567 병합",
    "sha256 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef 일치",
    "SEC 접수 0001140361-26-000123 의 13D/A",
    "CIK 0001140361 · 거래량 12345678901",
    "시각 1795921200000 ms · 11-29 12:00",
    "토큰 수 1,234 줄임 · token 예산 언급",
    "crates/proj-api/src/errors.rs · tools/relay/test/relay-test.sh",
    // RELAY-LOW 오탐 실례(검토자 제보): 문서 경로·snake 식별자·낙타 꼴 경로
    "문서 docs/tickets/AUDIT-MANUAL-2026-11-29.md",
    "식별자 manual_e2e_{broker,beta,deltas} · manual_e2e_broker_live_order_2026Q1_check",
    "경로 crates/proj-api/src/adminAreaRelayView/RelayAdminLinesQuery.rs",
    "가로줄 --------------------------------------",
    // RELAY-FIX-2 오탐 실례(검토자 12-01): 긴 경로 + 대문자 작업 ID 문장, 퍼센트 인코딩 긴 URL
    // docs/tickets/RELAY-MASK-FP-samples.md 표본 1(그대로)·표본 2(표본 1을 인용한 답)
    "할 일(읽기만, 값 가림): 1) docs/areas/01-data/deploy/COLLECT-HEALTH-RX2h.md §1 (1)~(7) 명령 그대로 2) sha256sum 앞 12자: 호스트 relay-deploy·deploy-host·relay-keys 3) 앱 DB PRAGMA user_version 4) docker compose ps 5) cat backup/ingest-pre-protect 6) grep -c '^INGEST_BUFFER_ALPHA=' .env (0 기대)",
    "오탐 표본 전달: 「할 일(읽기만, 값 가림): 1) docs/areas/01-data/deploy/COLLECT-HEALTH-RX2h.md §1 (1)~(7) 명령 그대로 2) sha256sum 앞 12자: 호스트 relay-deploy·deploy-host·relay-keys 3) 앱 DB PRAGMA user_version 4) docker compose ps 5) cat backup/ingest-pre-protect 6) grep -c '^INGEST_BUFFER_ALPHA=' .env (0 기대)」 — 경로를 바꾸면 통과",
    "docs/areas/01-data/deploy/COLLECT-HEALTH-RX2h.md 1절 명령 세트를 돌린다",
    "docs/areas/01-data/deploy/RT-LIVE-1.md 를 고쳤다",
    "docs/tickets/RX2-R3-reach.md·docs/jobs/VERIFY-RX2D1.md 확인",
    "docs/remaining/ProjX-Lab/RX2d1-plan.md 참고",
    "https://www.newswire.example.com/RssFeed/subjectcode/27-Earnings%20Releases%20And%20Operating%20Results/feedTitle/GlobeNewswire%20-%20Earnings%20Releases%20And%20Operating%20Results",
    "https://www.newswire.example.com/RssFeed/orgclass/1/feedTitle/GlobeNewswire%20-%20News%20about%20Public%20Companies",
    "https://search.example.com/search.naver?where=news&query=%EB%89%B4%EC%8A%A4%20%EC%86%8D%EB%B3%B4&sm=tab_opt&sort=1",
    "https://news.example.org/rss/search?q=%EB%89%B4%EC%8A%A4+%ED%86%B5%EC%8B%A0%EC%A6%9D%EA%B6%8C&hl=ko&gl=KR&ceid=KR:ko",
    "https://ko.example.org/wiki/%EB%89%B4%EC%9A%95_%EC%A6%9D%EA%B6%8C_%EA%B1%B0%EB%9E%98%EC%86%8C",
];

#[test]
fn secrets_rejected_without_echo() {
    for s in SECRETS {
        assert!(secret_reason(s).is_some(), "미탐: {s}");
        let e = check_text("요약", s, MAX_S, false).unwrap_err();
        assert_eq!(e.code, "secret");
        let v: String = s.split(' ').next_back().unwrap().chars().take(12).collect();
        assert!(v.len() < 8 || !e.msg.contains(&v), "오류에 값: {}", e.msg);
    }
}

#[test]
fn allowed_pass() {
    for s in ALLOWED {
        assert_eq!(secret_reason(s), None, "오탐: {s}");
    }
    assert!(check_ref("acc:0001140361-26-000123").is_ok());
    assert!(
        check_ref("sha:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef").is_ok()
    );
    assert!(check_ref("acc:5012-3456-11").is_err());
    assert!(check_ref("ghp_0123456789abcdefghijABCDEFGHIJ").is_err());
    assert!(check_ref("a,b").is_err() && check_ref("a\"b").is_err() && check_ref("").is_err());
}

#[test]
fn text_limits() {
    assert!(check_text("요약", "", MAX_S, false).is_err());
    assert!(check_text("요약", "", MAX_S, true).is_ok());
    assert!(check_text("요약", "a\u{1}b", MAX_S, false).is_err());
    assert!(check_text("요약", "줄\n바꿈\t탭", MAX_S, false).is_ok());
    assert!(check_text("요약", &"x".repeat(400), MAX_S, false).is_ok());
    assert!(check_text("요약", &"x".repeat(401), MAX_S, false).is_err());
    // 표시를 속이는 글자(검토 M1): CR·NEL·줄 구분·방향 제어
    for s in [
        "a\rA-main req",
        "a\u{85}b",
        "a\u{2028}b",
        "a\u{202E}b",
        "a\u{2066}b",
        "a\u{200F}b",
    ] {
        assert_eq!(
            check_text("요약", s, MAX_S, false).unwrap_err().code,
            "control_char",
            "{s:?}"
        );
    }
}

#[test]
fn mask_rules_match_tool() {
    let (b, m, n) = mask_attachment("a\nprivate_key =\nzzz\nb");
    assert_eq!((b.as_str(), m, n), ("a\n[가림]\n[가림]\nb\n", 2, 4));
    let (b, m, _) = mask_attachment("x\u{7}y\r\u{202E}\n");
    assert_eq!((b.as_str(), m), ("xy\n", 0));
    assert_eq!(mask_attachment(""), (String::new(), 0, 0));
    // RELAY-FIX-2: 첨부도 같은 판정 — 오탐 줄은 그대로, 비밀 줄만 가림
    let body = format!(
        "{}\n{}\n",
        ALLOWED[ALLOWED.len() - 1],
        SECRETS[SECRETS.len() - 2]
    );
    let (b, m, n) = mask_attachment(&body);
    assert_eq!((m, n), (1, 2));
    assert!(b.starts_with(ALLOWED[ALLOWED.len() - 1]) && b.ends_with("[가림]\n"));
}
