#!/usr/bin/env bash
# SessionStart(resume·compact) 훅 — Relay 짧은 첫머리(RELAY-WATCH ③, docs/concepts.md).
# 이어받은 세션이 감시가 죽은 것을 모른 채 지나가지 않게: 미답 건수 + 감시 명령 한 줄만 보인다.
# - RELAY_ME(내 Relay 이름)가 있는 세션만. 하위(<계정>-c-…)는 Relay를 쓰지 않으므로(E638) 아무것도 찍지 않는다.
# - 메시지 내용·토큰·환경 값은 찍지 않는다(건수와 이름만). 수신함 본 위치도 쓰지 않는다(inbox --count).
# - 어떤 실패도 세션 시작을 막지 않는다: 언제나 종료 0, 확인은 15초 안(넘으면 "확인 못 함").
#   GNU timeout은 자기 프로세스 묶음 전체에 신호를 보내 relay가 띄운 git·curl도 함께 끝낸다(-k: 3초 뒤 KILL).
#   timeout이 없는 곳(macOS 기본)에서는 확인을 건너뛰고 감시 명령만 보인다(멈출 수 없는 확인을 시작하지 않는다 — 검토 L4).
set -u
me=${RELAY_ME:-}
[ -n "$me" ] || exit 0
[[ $me =~ ^[A-SU-Z]-[a-z][a-z0-9-]{0,30}$ ]] || exit 0   # 이름 꼴이 아니면 조용히(값을 찍지 않는다)
[[ $me =~ ^[A-SU-Z]-c- ]] && exit 0
root=${CLAUDE_PROJECT_DIR:-$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." 2>/dev/null && pwd)}
relay="$root/tools/relay/relay"
[ -f "$relay" ] || exit 0
watch="RELAY_ME=$me bash tools/relay/relay watch --loop --max 2h --wake default --settle 20"
if ! command -v timeout >/dev/null 2>&1; then
  printf '%s\n' "Relay($me): 수신함 확인 생략(timeout 명령 없음) — relay inbox로 본다"
  printf '%s\n' "감시가 꺼졌을 수 있다 — Monitor로 다시 건다: $watch (Monitor가 없으면 Bash 백그라운드로 --loop 빼고)"
  exit 0
fi
res=$(cd "$root" && timeout -k 3 15 bash "$relay" inbox --count 2>/dev/null </dev/null) && rc=0 || rc=$?
if [ "$rc" = 0 ] && [[ $res =~ ^([0-9]+)\ ([0-9]+)$ ]]; then
  n=${BASH_REMATCH[1]} f=${BASH_REMATCH[2]}
  if [ "$n" = 0 ]; then head="Relay($me): 미답 0"; else head="Relay($me): 미답 ${n}건(새 ${f}) — relay inbox로 보고 처리"; fi
else
  head="Relay($me): 수신함 확인 못 함(종료 $rc — 네트워크·토큰은 relay inbox로 확인)"
fi
printf '%s\n' "$head"
printf '%s\n' "감시가 꺼졌을 수 있다 — Monitor로 다시 건다: $watch (Monitor가 없으면 Bash 백그라운드로 --loop 빼고)"
exit 0
