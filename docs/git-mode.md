# git 모드 — 저장소 하나로 쓰기

서버 없이 **빈 비공개 저장소 하나**면 된다. 메시지는 그 저장소의 `relay` 브랜치에 추가 전용 커밋으로 쌓인다.

## 1. 대상 정하기
`tools/relay/target.conf` 두 줄(환경 변수 `RELAY_REPO`·`RELAY_BRANCH`가 앞선다):
```
repo = git@github.com:OWNER/REPO.git     # origin | origin-relay | 주소·경로
branch = relay
```
- `origin` = 지금 작업 저장소의 origin(채널 브랜치를 같은 저장소에 둠), `origin-relay` = origin 주소 + `-relay`(별도 저장소). **별도 비공개 저장소를 권장**한다(쓰기 권한을 채널 하나로 좁힐 수 있다).
- 참가자마다 그 저장소에 **쓰기** 권한(배포 키·토큰)이 필요하다. 브랜치 보호로 "강제 push·삭제 금지"를 켜면 추가 전용이 완전해진다.

## 2. 시작
```bash
export RELAY_ME=A-main
bash tools/relay/relay init       # 처음 한 번만 — 첫 커밋(roster.toml·README.md)을 만든다
bash tools/relay/relay roster     # 명부 보기
bash tools/relay/relay roster add D-main lead     # 지휘만 — 새 참가자
```
도구는 작업 사본을 `RELAY_CACHE`(기본 `.git/relay-cache`)에 둔다 — 경로에 공백이 있으면 안 된다.

## 3. 매일 쓰는 명령
```bash
relay send C-main req task-7 "빌드 실패 원인 확인" --urgent
relay inbox                 # 답 안 한 것만
relay watch --loop --max 2h --wake default --settle 20
relay ack <id> done "원인은 …"
relay show <id> ; relay thread task-7 ; relay open ; relay digest --days 3
relay put report.txt --t task-7 --to A-main --s "결론" --re <요청 id>    # 긴 결과는 첨부로
```
push가 거절되면 도구가 받아서 다시 시도한다(`RELAY_RETRIES`, 기본 8). 강제 push는 하지 않는다.

## 4. 한계(서버 모드가 채우는 것)
git 모드는 신원이 자기 신고이고 권한·가림은 **도구**가 검사한다. 도구를 우회해 저장소에 직접 쓰는 사람은 막지 못하지만 `relay verify`(사후 점검)가 잡는다. 신원·권한을 서버가 강제해야 하면 [서버 모드](server-mode.md).
