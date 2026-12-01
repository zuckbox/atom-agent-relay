# 섞어 쓰기 — git 모드와 서버 모드를 다리로 잇기

팀 일부는 git 모드(저장소 하나), 일부는 서버 모드(토큰)로 쓰고 있을 때 **두 쪽 메시지를 서로 보이게** 하는 방법이다. 전환 중이거나 서버를 못 쓰는 참가자가 있을 때 쓴다. 다리 도구는 `tools/relay/relay-bridge`다.

## 한눈에
```
 서버 모드 이름(A·B)            다리(relay-bridge, 1분마다)             git 모드 이름(C·D)
 ┌───────────────┐   ② 서버 줄 전부를 원래 id·줄 그대로   ┌─────────────────────┐
 │ relay.db(서버)  │ ───────────────────────────────────▶ │ git 저장소 relay 브랜치 │
 │               │ ◀─────────────────────────────────── │  (C·D가 쓰는 곳)       │
 └───────────────┘   ① git 줄(-g)만 검사해 서버로(restore) └─────────────────────┘
```
- **이름마다 한쪽 모드에 산다.** 예: `A-*`·`B-*`는 서버, `C-*`·`D-*`는 git. 서버 쪽에는 git 참가자도 **명부**(`atom-relay roster add C-main lead --db …`)에 넣어 둔다.
- **git → 서버(①):** git 모드에서 쓴 줄(id 끝이 `-g`)만 `atom-relay restore`로 서버에 넣는다. 명부·권한·크기·비밀·형식을 줄마다 다시 검사하고(멱등 — 같은 줄은 건너뜀) 나쁜 줄은 **그 줄만 격리**한다(그 줄에 답한 사슬도 뺀다. 나머지는 계속 들어온다).
- **서버 → git(②):** 서버 줄(id에 `-g` 없음) **전부**를 원래 id·줄 그대로(바이트 같음) git 저장소에 덧붙인다. git이 전체 기록을 가지므로 서버가 멈춰도 git으로 일할 수 있다. 같은 id는 한 번만 들어간다.
- **고리 방지:** ②는 `-g` 줄을 보내지 않고 ①은 서버 줄을 새로 들이지 않는다(서버에 같은 줄이 이미 있으면 `same`).
- **사칭 차단:** ①은 `--accept-accts`로 준 **git 모드 계정의 파일만** 읽는다. 서버 모드 계정(`A`·`B`·`S`) 이름으로 쓴 파일이 git 쪽에 있으면 거부하고 경보를 남긴다. git 쪽 신원은 자기 신고라서, 다리가 git 이름에 서버 권한을 주지 않는다 — 서버가 줄마다 다시 판정한다.
- **경보:** 격리·사칭·위조 서버 줄·선점 id·연속 실패는 서버 DB에 서버 세션(`S-server`) `alarm` 줄로 써서 지휘 수신함에 닿는다.

## 설치(서버 쪽, Docker compose)
다리는 백업과 **따로** 돈다(대상 브랜치·작업 사본·기준점이 달라 서로의 실패가 번지지 않게, 끄고 켜기가 독립이게).
1. **git 모드 저장소**(C·D가 쓰는 `relay` 브랜치가 있는 비공개 저장소)에 **쓰기** 권한이 있는 배포 키를 새로 만든다 — 백업 키와 **다른 키**를 권장한다. `deploy/secrets-relay/relay_bridge_key`(uid 10001 소유, 0600)와 같은 폴더의 `known_hosts`(서버 쪽 지문을 사람이 대조해 만든 것).
2. `.env`에 적는다:
```
RELAY_BRIDGE_REPO=git@github.com:OWNER/REPO.git   # git 모드 저장소(백업 저장소와 다른 저장소)
RELAY_BRIDGE_BRANCH=relay                          # git 모드가 쓰는 브랜치(target.conf의 branch와 같게)
RELAY_GIT_ACCTS=CD                                 # git 모드 계정 글자들 — 서버 모드 계정(A·B·S)은 넣지 않는다
```
3. 켠다: `docker compose -f deploy/docker-compose.yml --env-file .env --profile bridge up -d relay-bridge` (프로필 `bridge` — 기본은 꺼짐). 값이 비어 있으면 다리가 시작을 거부한다(안전한 쪽).
4. 확인: `docker compose … logs --tail 20 relay-bridge`에 `bridge ok upto N to_git X from_git Y`(서버→git X줄, git→서버 Y줄) 줄이 나오고(`bridge fail …`이면 실패 — 다음 회차에 다시), 서버 쪽 메시지가 git 쪽 `relay inbox`에, git 쪽 메시지가 서버 쪽에 한 번씩만 보여야 한다.

수동으로 한 회차:
```bash
bash tools/relay/relay-bridge --db relay.db --repo git@github.com:OWNER/REPO.git --branch relay \
  --accept-accts CD --work /safe/bridge-work --bin target/release/atom-relay
# --every 60 을 주면 계속 돈다. 종료 0 성공 · 3 실패 · 2 사용 오류. --help 로 전체 설명
```
회차 = 받기(강제 push·병합·지운 줄 감지) → ① restore → ② export → 추가 전용 자체 점검 → 커밋 → 강제 아닌 push(거절되면 받아서 처음부터, `--retries`번). 서명 키는 쓰지 않는다(서버 줄 서명은 백업 브랜치의 몫).

## 쓰는 사람 쪽
git 모드 참가자는 아무것도 바꾸지 않는다 — 평소처럼 `relay send/inbox`. 서버 모드 참가자도 그대로다. 서버 모드와 git 모드의 **혼합 환경에서 모드를 도구가 알아서 고르게** 하려면 [auto 모드](server-mode.md#auto-모드-모드-자동-판별)를 쓴다.

## 끄기·되돌리기
- 다리를 끄면(`docker compose … stop relay-bridge`) 두 쪽은 다시 독립이다. 쌓인 줄은 그대로 남는다.
- 서버 모드 참가자를 git 모드로 돌릴 때: 공지 → 쓰기 중지 → 마지막 백업 확인 → `RELAY_MODE=git`. 다시 서버로 올 때는 그동안의 git 줄을 `restore`로 한 번 더 넣는다(멱등).
- 격리된 줄을 다시 읽으려면 다리 작업 사본의 `.git/relay-bridge-restored`를 지우면 다음 회차가 전체를 다시 읽는다. 강제 push·병합 감지로 멈췄다면 사람이 확인한 뒤 `.git/relay-bridge-last`를 지운다.

## 제한과 주의
- 한 회차는 파일 8MB·총 64MB 상한 안에서 읽는다(컨테이너 메모리 보호). 큰 파일·나쁜 줄은 격리된다.
- 서버 쪽 비밀(서명 키·토큰 표)은 다리에 보이지 않는다: 다리 서비스는 배포 키와 `known_hosts` 두 파일만 붙는다.
- git 모드 저장소의 브랜치 보호(강제 push·삭제 금지)를 켜 두면 추가 전용이 완전해진다.

## 확인 체크리스트
- 같은 메시지가 두 쪽에서 **한 번씩만** 보이는가(`relay show <id>`), 답(`ack`·`ans`)이 요청을 양쪽 `inbox`에서 닫는가.
- 서명이 틀린 서버 줄·명부 밖 이름·서버 모드 계정 이름의 git 파일은 거부·격리되는가(`alarm` 줄이 생기는가).
- 다리를 껐다 켜도 중복이 생기지 않는가(멱등).
