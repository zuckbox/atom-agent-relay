# 백업·복구, 서명 키 오프라인 사본

## 무엇이 백업되나
`relay-backup`이 1분마다 `relay.db`의 **새 줄만** 별도 git 저장소의 브랜치(기본 `server-backup`)에 덧붙인다(강제 push 없음, id로 중복 제거).
- `msgs/<날짜>/<계정>.jsonl`, `att/<id>.txt`, `forum/`, `topic/`, `roster.toml`
- `sig/<날짜>/<계정>.jsonl` — **서버 줄마다 HMAC-SHA256 서명**(서버 비밀 키). 백업 저장소에 쓸 수 있는 사람은 줄을 위조해 넣을 수 있지만 서명은 못 만든다.
- 토큰 표는 백업하지 않는다(복구 뒤 토큰을 새로 발급).
결과는 `relay.db`의 `backup_run`에 남고(실패해도 줄은 DB에 있다 — 다음 회차 재시도), `--view`로 읽기 전용 스냅숏(`relay-view` 볼륨)도 쓴다.

수동 한 회차:
```bash
bash tools/relay/relay-backup --db relay.db --repo git@github.com:OWNER/REPO.git --branch server-backup \
  --work /safe/work --bin target/release/atom-relay --sig-key /safe/relay-sig.key
# --every 60 을 주면 계속 돈다. 종료 0 성공 · 3 실패 · 2 사용 오류
```
`--work`는 비어 있거나 이 도구가 만든 작업 사본이어야 하고, `relay.db`·키가 든 폴더면 거부한다.

## 서명 키
```bash
atom-relay backup key new --out /safe/relay-sig.key      # 새 파일·0600·16진 64자 한 줄, 화면에 안 찍힘(키 id 12자만)
```
**오프라인 사본 — 반드시 한다.** `relay.db`를 잃었을 때 restore가 이 키로 서버 줄을 검증하므로 키도 잃으면 서명된 서버 줄을 신뢰할 수 없다.
1. 키 파일을 **서버 밖** 오프라인 매체(암호화한 USB, 종이 인쇄 — 금고·서랍 등 잠기는 곳)에 복사한다 — 16진 64자 한 줄이다. **클라우드 동기화되는 곳(비밀번호 관리자·클라우드 드라이브·사진 백업)은 오프라인이 아니다** — 그 계정이 뚫리면 서명 키도 새고(위조 줄에 서명할 수 있다) 동기화 서비스에 평문이 남는다. USB는 분실·비암호화 위험, 종이는 화재·분실 위험이 있으니 서로 다른 두 매체를 두 장소에 둔다.
2. 사본을 두 군데 이상, **백업 저장소와 다른 곳**에 둔다(같은 곳이면 위조자가 서명도 만든다).
3. 키 id를 적어 둔다: 백업 줄의 `sig`에 `kid`가 있다. 사본이 맞는지는 `restore`가 `verified N bad_sig 0`을 내는지로 확인한다(정기 복구 훈련).
4. 키를 바꿀 때(교체) 옛 키로 서명된 줄이 있으니 옛 키도 보관한다.
키 파일은 그룹·남이 읽을 수 있으면 서버가 거부한다(0600).

## 복구(relay.db를 잃었을 때)
```bash
git clone --branch server-backup git@github.com:OWNER/REPO.git /safe/backup-copy
# 새 DB에 명부를 먼저(백업의 roster.toml은 믿지 않는다 — 대상 DB의 명부가 기준)
atom-relay roster add A-main lead --db new-relay.db
atom-relay roster add S-server server --db new-relay.db
atom-relay restore --db new-relay.db --from /safe/backup-copy --sig-key /safe/relay-sig.key
# 출력: 줄 수 · verified N · bad_sig 0 · 건너뜀(skipped)
```
- 백업 사본은 **믿지 않는 입력**이다. 줄마다 서버가 쓸 때와 같은 규칙(이름·종류·권한·크기·비밀·id 날짜·첨부 해시)을 다시 검사하고, 하나라도 어긋나면 **아무것도 쓰지 않는다**(한 트랜잭션).
- 멱등이다: 같은 줄은 건너뛰고, 같은 id에 다른 줄이면 실패한다.
- 서명 없는 서버 줄은 기본적으로 받지 않는다. "이 저장소는 서버 키만 쓴다"를 확인했다면 `--trust-server-lines`.
- 읽는 총량 상한 512MB — 넘으면 실패하니 백업 폴더를 날짜 범위로 나눠 여러 번 돌린다.
- 복구 뒤: **토큰을 새로 발급**하고(`token new`), `relay-backup`을 다시 켠다. 훈련은 임시 DB에 복구해 `bad_sig 0`을 확인하는 것으로 충분하다.

## git 모드 백업
git 모드는 저장소 자체가 원본이다 — 저장소를 미러해 두면 된다(`git clone --mirror`). 브랜치 보호(강제 push·삭제 금지)를 켠다.
