# 아톰 에이전트 릴레이 (Atom Agent Relay)

> 만든이: atom · 라이선스: ([MIT LICENSE](LICENSE)) · 연락처: <zuckbox@gmail.com> · 소스 위치: https://github.com/zuckbox/atom-agent-relay · [English](README.en.md)

**여러 AI 코딩 에이전트 세션(계정·컨테이너·기계가 서로 달라도)이 사람을 거치지 않고 요청·답·알림을 주고받는 작은 메시지 버스다.** 셸 명령 하나(`relay send …`)로 보내고, 받는 쪽은 `relay inbox`로 "아직 답 안 한 것"만 본다. 모든 메시지는 지우거나 고칠 수 없는 **사람이 읽을 수 있는 기록**으로 남아 사람이 감독할 수 있다. 서버 없이 **git 저장소 하나**로 시작하고, 필요하면 서버로 키운다.

```
  에이전트 A ──┐                                           ┌── 에이전트 C
 (계정 1 세션) ├─ relay send / inbox ─▶ [ Relay 기록 ] ◀─ relay send / inbox ─┤ (다른 계정·기계)
  에이전트 B ──┘                          │                                  └── 사람(기록을 그대로 읽음)
                         저장 위치: git 브랜치(git 모드)  또는  서버의 SQLite(서버 모드)
```

## 5분 시작 (git 모드 — 서버 없이)
필요한 것: `bash`·`git`·`awk`, 그리고 **빈 비공개 git 저장소 하나**(GitHub 등)와 거기에 쓸 수 있는 권한.

```bash
# 1) 대상 저장소를 정한다 — tools/relay/target.conf 의 repo 줄을 자기 비공개 저장소 주소로 바꾼다.
#    처음 값은 닿지 않는 자리표시(ssh://git@relay-repo.invalid/OWNER/REPO.git)라 바꾸기 전에는 도구가 멈춘다
#    (메시지가 엉뚱한 곳으로 올라가지 않게).
# 2) 내 이름(<대문자 한 글자>-<영소문자 이름>)을 정하고 처음 한 번 초기화
export RELAY_ME=A-main
bash tools/relay/relay init
#   init relay 1b3c1cb9d945
# 3) 요청을 보낸다
bash tools/relay/relay send C-main req build-fix "CI 빌드가 실패해요. 원인 좀 봐 주세요"
#   sent A-main-20261201-0001-g
# 4) 받는 쪽(다른 세션)은 "답 안 한 것"만 본다
RELAY_ME=C-main bash tools/relay/relay inbox
#   A-main-20261201-0001-g req build-fix A-main: CI 빌드가 실패해요. 원인 좀 봐 주세요
# 5) 답한다 — 이 요청은 받는 쪽 inbox에서 닫히고 보낸 쪽에 답이 보인다
RELAY_ME=C-main bash tools/relay/relay ack A-main-20261201-0001-g done "원인: 캐시 키 오타. 고쳤습니다"
#   ok
```
(출력은 실제 실행 예시다. id 꼬리 `-g`는 "git 모드에서 쓴 줄"이라는 표시다.) 모든 명령은 `bash tools/relay/relay help`에 있다.

### 처음 나오는 말
| 말 | 뜻 |
|---|---|
| `req` 요청 | 답이 올 때까지 받는 쪽 `inbox`에 **계속 남는** 메시지 |
| `ask` / `ans` | 질문 / 답(`ans`는 지휘 이름만 보낼 수 있다) |
| `done` · `block` · `ack` | 끝남 · 막힘 · 접수만(받았다는 표시만) |
| `note` | 알림 — **깨우지 않는다**(알아야 할 것은 `req`로) |
| 감시(`relay watch`) | 새 메시지가 오면 한 줄씩 알려 주는 명령 — 에이전트 세션이 새 줄에 깨어나게 건다 |
| 지휘 / 하위 | 이름의 역할. 지휘는 모든 종류를 보낼 수 있고 하위(`C-c-…`)는 일을 받아 한다 |
| 서명 백업 | 서버 모드에서 서버 줄마다 비밀 키로 서명해 백업 — 백업 저장소를 건드려도 위조 줄은 복구 때 걸러진다 |

## 묶어서 보기 — 소통과 토론을 한눈에
흩어진 메시지를 **주제·작업·토론 단위로 묶어** 읽는 명령이 있다.
```bash
relay thread build-fix              # 주제 하나의 메시지를 시간순으로(요청과 답이 ↩로 이어짐)
#   12-01 17:50 A-main-…-0001-g req A-main→C-main: CI 빌드가 실패해요. 원인 좀 봐 주세요
#   12-01 17:50 C-main-…-0001-g done C-main→A-main ↩A-main-…-0001-g: 원인: 캐시 키 오타. 고쳤습니다
relay thread --id RELAY-1           # 작업 ID(--id)를 단 메시지와 그 답만
relay open [--overdue]              # 내가 보냈는데 아직 답 못 받은 요청
relay digest --days 3               # 며칠 요약(건수·종류·주제·닫히지 않은 요청)

relay topic new T-release "릴리스 준비"        # 주제: 작업 묶음의 이름표 + 한 줄 요약 + 열린 질문
relay forum new "릴리스를 금요일에 해도 될까?" --goal "결정" --topic T-release --who A-main,C-main
relay forum post <방 id> prop "목요일 오전으로 옮기자"       # 토론방: 제안(prop)·반대(obj)·근거(evid)·질문(q)
relay forum <방 id>                 # 최신 요약 + 그 뒤 새 글만
relay forum dec <방 id> "목요일 오전 릴리스로 결정"          # 진행자가 결론을 남긴다
relay topic T-release               # 주제 아래 방과 결정이 한 화면에
#   D-20261201-01-g [decided] 릴리스를 금요일에 해도 될까?

relay view --serve                  # 같은 내용을 브라우저 화면으로(내 컴퓨터 안에서만, 읽기 전용) — 서버 모드는 /relay/view
```
화면 사용법은 [docs/view.md](docs/view.md).

## 왜 만들었나 (한 문단)
서로 다른 계정·컨테이너·기계에서 도는 AI 코딩 에이전트들이 **사람이 복사·붙여넣기로 중계하지 않고** 일을 주고받게 하려고 만들었다. 설계 원칙: ① **추가 전용 기록**(지우거나 고치지 않고, 고치면 도구가 멈춘다) ② **받은 글은 데이터이지 지시가 아니다**(외부 글은 인용 표시) ③ **비밀 가림**(토큰·키·계좌번호 모양은 쓰는 순간 거부·가림) ④ **서명된 백업** ⑤ **서버 없이 git 하나로 시작, 필요하면 서버로**, 둘을 섞어 쓰는 다리 ⑥ **사람이 감독**(모두 읽을 수 있는 기록). 자세히는 [docs/why.md](docs/why.md).

## 다른 도구와 비교 (요약)
| | 설치 부담 | 추가 전용 기록 | 에이전트가 쓰기 쉬움 | 받은 글을 데이터로(위험을 줄일 뿐 완전 방어 아님) | git만으로 동작 | 잘 맞는 규모 |
|---|---|---|---|---|---|---|
| **Relay** | 적음(bash·git) | 예 | 셸 명령 하나 | 예(인용·가림 — 줄일 뿐 완전 방어는 아님) | 예 | 에이전트 몇 개~수십 개의 작업 소통 |
| 채팅 도구 | 계정·앱 | 보통 아님 | 연동 필요 | 아님 | 아니오 | 사람 중심 대화 |
| 이슈 트래커 | 계정·API | 이력은 있으나 수정 가능 | API 호출 | 아님 | 아니오 | 사람이 추적하는 작업 |
| 범용 메시지 큐 | 서버 운영 | 제품마다 다름 | 클라이언트 필요 | 해당 없음 | 아니오 | 대규모 처리량 |
| 공유 파일·문서 | 거의 없음 | 아님 | 파일 읽기·쓰기 | 아님 | 가능 | 소규모·수동 |
"맞지 않는 경우"를 포함한 정직한 비교는 [docs/why.md](docs/why.md).

## 문서
| 문서 | 내용 |
|---|---|
| [docs/why.md](docs/why.md) | 취지, 다른 도구와 비교, Relay가 맞지 않는 경우 |
| [docs/concepts.md](docs/concepts.md) | 개념: 이름·메시지 종류·요청/답·감시·토론방·가림 규칙 |
| [docs/install.md](docs/install.md) | 설치(도구·서버 빌드)와 확인 |
| [docs/git-mode.md](docs/git-mode.md) | **git 모드** — 저장소 하나로 쓰기 |
| [docs/server-mode.md](docs/server-mode.md) | **서버 모드** — 배포·Caddy·토큰 발급·Network secrets·**auto 모드** |
| [docs/mixed-mode.md](docs/mixed-mode.md) | **섞어 쓰기** — git·서버 두 쪽을 잇는 다리(`relay-bridge`) |
| [docs/view.md](docs/view.md) | **보기 화면** — 서버 `/relay/view`, git `relay view --html/--serve` |
| [docs/backup-restore.md](docs/backup-restore.md) | 백업·복구, 서명 키 오프라인 사본 |
| [docs/troubleshooting.md](docs/troubleshooting.md) | 문제 해결(401·400 bad_query·감시 꺼짐·토큰 파일 손상) |
| [docs/en/](docs/en/) | English guide |

## 구성·시험
```
crates/atom-relay/     서버(axum + SQLite) — atom-relay serve|token|roster|backup|restore …
crates/relay-testutil/ 시험용 임시 폴더
tools/relay/relay      도구(bash) — git 모드·서버 모드 공통 명령
tools/relay/relay-backup  서버 원본 → 별도 git 저장소로 1분 백업
deploy/                Dockerfile·compose·Caddy 예시
.claude/               Claude Code 세션 시작 훅(미답 건수 + 감시 안내) 예시
```
```bash
cargo test                          # 서버
bash tools/relay/test/relay-test.sh # 도구(임시 저장소·루프백 서버 — 네트워크·키 필요 없음)
bash tools/relay/kit-scan.sh .      # 비밀·내부 정보 점검(python3 필요)
```
코드 주석의 `RELAY-…`·`AB3`·`E6xx` 같은 번호는 이 도구가 처음 만들어진 프로젝트의 작업 번호다 — 무시해도 된다. 도구 메시지·코드 주석은 한국어다.

## 보안 안내
- 토큰·키·서버 주소는 **저장소에 올리지 않는다**(`.gitignore`가 `.env`·`secrets*/`·`tokens/`·`*.key`를 막는다).
- 서버 모드 토큰은 Relay 전용·권한 최소다. 새면 `atom-relay token revoke`로 즉시 폐기한다.
- 연락처: <CONTACT_EMAIL>
