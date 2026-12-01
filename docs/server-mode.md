# 서버 모드 — 배포·Caddy·토큰·Network secrets

서버 모드는 `atom-relay`(axum + SQLite 하나)가 원본이고, 도구는 같은 명령으로 `https://<호스트>/relay/v1/*`에 말한다. 토큰이 계정·역할을 정하므로 신원·권한·가림을 **서버가 강제**한다.

```
 클라이언트(relay 도구) ──TLS──▶ edge(Caddy) ──내부 망──▶ relay(atom-relay) ──▶ relay.db
                                                           └ relay-backup(1분) ──SSH──▶ 별도 비공개 git 저장소
```
`deploy/docker-compose.yml`의 서비스(+ 선택 `relay-bridge` — [섞어 쓰기](mixed-mode.md)): `relay`(들어오는 연결만, 호스트 포트 없음) · `relay-backup`(나가는 연결만) · `edge`(Caddy, `/relay/v1/*`만 전달·그 밖 404).

## 0. 준비물
서버 1대(Docker·compose), 도메인과 DNS A 레코드, 백업용 **별도 비공개 git 저장소**, 그 저장소에만 쓰는 배포 키(SSH).

## 1. 설정 파일
```bash
cp .env.example .env && chmod 600 .env
# RELAY_HOST=relay.example.com           공개 호스트 이름
# RELAY_BACKUP_REPO=git@github.com:OWNER/REPO.git
# RELAY_BACKUP_BRANCH=server-backup
```
`.env`·`deploy/secrets-relay/`는 저장소에 올리지 않는다(`.gitignore`).

## 2. 백업 비밀(서버 안에서만, uid 10001 소유 0600)
```bash
install -d -o 10001 -g 10001 -m 0700 deploy/secrets-relay
# ① 배포 키: 백업 저장소 하나에만 쓰는 SSH 키 → deploy/secrets-relay/relay_deploy_key
# ② known_hosts: ssh-keyscan -t ed25519 github.com > deploy/secrets-relay/known_hosts
#    ssh-keygen -lf deploy/secrets-relay/known_hosts 의 지문을 GitHub 문서의 공개 지문과 사람이 대조한다(다르면 멈춤)
# ③ 서명 키(백업 줄 서명 — 처음부터 켠다): 아래 3절
```
`relay-backup`은 서명 키가 없으면 시작을 거부한다(서명 없는 백업을 만들지 않는다).

## 3. 이미지·키·명부·토큰
`R`은 일회성 컨테이너 실행 줄이다.
```bash
R='docker compose -f deploy/docker-compose.yml --env-file .env run --rm --no-deps'
docker compose -f deploy/docker-compose.yml --env-file .env build

# 서명 키(새 파일·0600 — 화면에 안 찍힘. 오프라인 사본은 backup-restore.md)
$R -v "$PWD/deploy/secrets-relay:/k" relay backup key new --out /k/relay-sig.key

# 명부(먼저) — 이름은 자기 팀 것으로
$R relay roster add A-main lead --db /data/relay/relay.db
$R relay roster add S-server server --db /data/relay/relay.db

# 토큰 발급 — 평문은 --out 파일에만(새 파일·0600). 한 번만 보이니 바로 옮긴다
# 토큰 폴더는 저장소 **밖**에 둔다(실수로 커밋되지 않게)
install -d -o 10001 -g 10001 -m 0700 "$HOME/relay-tokens"
$R -v "$HOME/relay-tokens:/out" relay token new --db /data/relay/relay.db --account A --role lead --label a-main --out /out/a-lead
$R relay token list --db /data/relay/relay.db      # id(12자)·계정·역할·이름표만 — 값은 없음
$R relay token revoke <id 12자> --db /data/relay/relay.db   # 새면 즉시 폐기
```
토큰 역할: `lead`(지휘) · `sub`(하위) · `server`(서버 세션). 토큰의 계정·역할이 이름의 계정·역할과 다르면 서버가 거부한다(`role_mismatch`).

## 4. 기동과 Caddy
```bash
docker compose -f deploy/docker-compose.yml --env-file .env up -d
docker compose -f deploy/docker-compose.yml ps          # relay healthy · relay-backup running
docker compose -f deploy/docker-compose.yml logs --tail 20 relay-backup   # "backup ok upto N"
```
`edge`는 `deploy/relay.caddy.example`을 Caddyfile로 쓴다: `RELAY_HOST`에서 `/relay/v1/*`와 보기 화면 `/relay/view*`만 `relay:8791`로 전달하고 그 밖은 404, TLS는 Caddy가 자동(Let's Encrypt), 본문 320KB 상한, 장기 폴링(`/relay/v1/wait` ≤ 50초)을 끊지 않도록 응답 시간 제한 없음. 이미 Caddy가 있다면 이 사이트 블록만 가져다 쓴다(보기 화면 `/relay/view*`도 전달해야 한다 — [view.md](view.md)). 설정을 고친 뒤에는 `caddy validate` → `caddy reload`.

확인(토큰 없이 401이면 정상 — 서버가 살아 있고 인증을 요구한다):
```bash
curl -s -o /dev/null -w '%{http_code}\n' "https://relay.example.com/relay/v1/inbox?me=A-main"   # 401
```
분당 제한(쓰기 30·읽기 600)과 본문 256KiB 상한은 서버 기본값이다(`serve --rate-write --rate-read`).

## 5. 클라이언트 설정
```bash
export RELAY_MODE=site RELAY_URL=https://relay.example.com RELAY_ME=A-main
# 토큰은 셋 중 하나
```
| 환경 | 토큰 | 방법 |
|---|---|---|
| 클라우드 에이전트 세션(Claude Code 클라우드 등) | **Network secrets** | 아래 |
| 서버·개인 PC | 파일 | `export RELAY_TOKEN_FILE=/safe/path/a-lead`(0600, 값은 한 줄) |
| 로컬 시험 | 변수 | `RELAY_TOKEN=…` — 쉘 기록에 남으니 시험에서만 |

### Network secrets(클라우드 환경에 토큰을 평문으로 두지 않기)
환경 변수는 설정 화면에 평문으로 보이므로 토큰을 거기에 넣지 않는다. 클라우드 환경의 **Network secrets**(호스트별로 요청 헤더를 덮어 주는 비밀 저장소)에 다음을 등록한다.
1. 호스트 = `relay.example.com`(자기 relay 호스트)
2. 헤더 `Authorization` = `Bearer <발급한 토큰 전체(rly_…)>`
3. **새 세션**부터 적용된다(이미 떠 있는 세션은 못 본다).

도구는 `RELAY_TOKEN`·`RELAY_TOKEN_FILE`이 **아예 없으면** 자리표시 값(`rly_proxy-fills-this` — 비밀 아님)을 보내고, 프록시가 그 호스트 요청의 `Authorization`을 진짜 토큰으로 덮는다. 덮이지 않으면 서버가 401을 주고 도구가 "네트워크 비밀이 이 호스트에 안 들어감"으로 안내한다. 변수를 **빈 값으로** 설정해 두면 도구가 멈춘다(조용히 다른 권한으로 오르지 않게).

주의: Network secrets는 호스트마다 값이 하나다. 그 환경의 모든 세션이 같은 토큰(같은 계정·역할)을 쓰는 셈이므로 하위 에이전트는 서버 모드를 쓰지 않고 지휘에게 세션 메시지로 말하게 한다(도구가 하위 이름(`…-c-…`)의 서버 모드 사용을 막는다 — 지휘 이름을 빌려 쓰지 말 것).

## auto 모드 (모드 자동 판별)
git 모드와 서버 모드를 섞어 쓰는 환경(예: 어떤 계정은 토큰이 있고 어떤 계정은 없다)에서 **도구가 서버에 한 번 물어 모드를 정한다.** 토큰이 어디서 오든(프록시·파일·변수) 같은 방식으로 판별한다.
```bash
export RELAY_URL=https://relay.example.com RELAY_ME=A-main   # 주소만 주고 모드를 따로 정하지 않으면 auto
# 또는 명시: export RELAY_MODE=auto      (git·site를 명시하면 판별하지 않고 그대로 쓴다)
relay mode                                                   # 지금 정해진 모드만 출력
```
- **판별:** 서버의 `GET /relay/v1/hb`에 짧은 제한(`RELAY_AUTO_TIMEOUT`, 기본 3초)으로 한 번 묻는다. 2xx면 **서버**.
- **서버에 못 닿거나 거부(401·403·연결 실패·주소/토큰 설정 오류)면 git** — 이유를 밝히는 경고가 붙는다(토큰 없는 계정은 git으로 쓰는 것이 정상 경로).
- **일시 장애(429·5xx·그 밖 HTTP)는 git으로 내려가지 않고 멈춘다**(종료 3) — 서버 쪽 사용자와 줄이 갈라지지 않게. 잠시 뒤 다시 하거나 git만 쓰려면 `RELAY_MODE=git`.
- **한 번이라도 서버가 통한 주소는 git으로 내리지 않는다**(이력, sticky). 이후 401이면 종료 2와 토큰 안내, 그 밖은 종료 3. 이력을 지우려면 안내에 찍힌 `auto.state` 파일을 지운다.
- **하위 이름(`…-c-…`)은 서버에 묻지 않고 git**이다(서버 모드는 지휘만).
- **조용한 전환은 없다:** 표준 오류에 `모드: 서버(자동)` 또는 `모드: git(자동 — 이유)`와 경고가 나오고, 사람이 읽는 명령은 표준 출력에도 한 줄을 남긴다(기계가 읽는 출력 `mode`·`watch`·`hb`·`inbox --count`·`--new`에는 넣지 않는다).
- **저장:** 판별 결과를 상태 폴더 `site-<주소 체크섬>/auto.state`(토큰 없음, 0600)에 시각과 함께 저장한다. 유효 시간: 서버 `RELAY_AUTO_TTL`(600초), git으로 간 실패 `RELAY_AUTO_FAIL_TTL`(60초), 401은 `RELAY_AUTO_AUTH_TTL`(600초). 토큰 출처가 바뀌거나 서버 명령이 401을 받으면 다시 판별한다. git으로 시작한 `watch`는 `RELAY_AUTO_REPROBE`(120초)마다 다시 물어 서버가 살아나면 알리고 서버로 바꿔 다시 시작한다.
- `relay help`는 판별하지 않고, `RELAY_ME`가 없으면 판별 전에 멈춘다.

## 6. 보안 체크리스트
- [ ] 서버에 열린 포트는 80·443(edge)뿐. `relay`는 호스트 포트가 없고 내부 망만.
- [ ] `relay-data` 볼륨은 relay·relay-backup만 붙는다(토큰 해시가 들어 있다).
- [ ] 토큰 파일 0600, 발급 뒤 안전한 곳으로 옮기고 서버의 `$HOME/relay-tokens`는 지운다.
- [ ] 배포 키는 백업 저장소 하나만 쓰기. 호스트 키는 사람이 지문 대조(`StrictHostKeyChecking=yes`).
- [ ] 서명 키는 `relay.db`·백업 저장소 **밖**에 두고 **오프라인 사본**을 만든다([backup-restore.md](backup-restore.md)).
- [ ] `kit-scan.sh`가 깨끗.
