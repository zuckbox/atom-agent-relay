# relay-test.sh가 source 하는 절(RELAY-VIEW) — git 모드 `relay view`. 단독 실행 아님(ok·bad·scen·r·expect_* 를 쓴다).
# ===== 16b. relay view(읽기 전용 보기 — git 모드) =====
scen sv
expect_ok "view 요청" A-main send C-main req VW1 "첫 요청 <script>window.__xss=1</script>"
VREQ=$(mid)
expect_ok "view 늦은 요청" A-main send C-main req VW2 "<img src=x onerror=\"window.__xss=2\">" --due 2026-11-01
expect_ok "view 답" C-main send A-main done VW1 "javascript:window.__xss=3" --re "$VREQ"
expect_ok "view 링크 표본" A-main send C-main note VW3 '<a href="javascript:window.__xss=4">x</a>'
printf '정상 줄\npassword: hunter2hunter2\n끝\n' > "$TMP/view-att.txt"
expect_ok "view 첨부" A-main put "$TMP/view-att.txt" --t VW1 --to C-main --s "첨부 있음"
expect_rc "view 인자 없음" 2 A-main view
expect_rc "view --html·--serve 동시" 2 A-main view --html "$TMP/v0" --serve
expect_rc "view 잘못된 포트" 2 A-main view --serve 80
expect_rc "view 모르는 옵션" 2 A-main view --html "$TMP/v0" --write
expect_ok "view --html" A-main view --html "$TMP/view1"
for f in index.html app.js app.css data.js; do [ -s "$TMP/view1/$f" ] && ok || bad "view 산출물 $f"; done
if node -e '
  const vm=require("vm"),fs=require("fs"),w={};vm.runInNewContext(fs.readFileSync(process.argv[1],"utf8"),{window:w});
  const D=w.RELAY_DATA; if(!D||!Array.isArray(D.lines)||D.lines.length<5) process.exit(1);
  D.lines.forEach(l=>JSON.parse(l));
  const a=Object.values(D.atts); if(a.length!==1||a[0].includes("hunter2")||!a[0].includes("[가림]")) process.exit(2);
' "$TMP/view1/data.js"; then ok; else bad "view data.js: 줄·첨부 가림 (node rc=$?)"; fi
cmp -s "$ROOT/tools/relay/view/app.js" "$TMP/view1/app.js" && ok || bad "view app.js는 원본 그대로"
# --days 로 오래된 날을 뺀다(시험 시각 고정: 모든 줄이 오늘) → 0일은 거부, 1일은 통과
expect_rc "view --days 0 거부" 2 A-main view --html "$TMP/v0" --days 0
expect_ok "view --days 1" A-main view --html "$TMP/view2" --days 1
# 두 번째 겹(git 모드): 쓰기 검사를 거치지 않고 저장소에 들어온 비밀 모양 줄은 보기에서 [가림]
raw; ( cd "$TMP/raw" && git config user.name t && git config user.email t@invalid \
  && mkdir -p msgs/2026-11-29 && printf '{"id":"C-main-20261129-0900","ts":%s,"fr":"C-main","to":["A-main"],"k":"note","t":"RAW","s":"key ghp_ABCDEFGHIJKLMNOPQRSTUV"}\n' "$T0" >> msgs/2026-11-29/C.jsonl \
  && printf '{"id":"C-main-20261129-0901","ts":%s,"fr":"C-main","to":["A-main"],"k":"done","t":"RAW","re":"A-main-20261129-0002-g","s":"key ghp_ABCDEFGHIJKLMNOPQRSTUV"}\n' "$T0" >> msgs/2026-11-29/C.jsonl \
  && git add -A && git commit -qm raw && git push -q origin HEAD:relay ) >/dev/null 2>&1
expect_ok "view 두 번째 겹 --html" A-main view --html "$TMP/view3"
if grep -q 'ghp_ABCDEF' "$TMP/view3/data.js"; then bad "view: 비밀 모양 줄이 data.js에 남음"; elif grep -q 'RAW' "$TMP/view3/data.js" || grep -q 'C-main-20261129-0900' "$TMP/view3/data.js"; then ok; else bad "view: 가림 줄이 사라짐(표시는 남아야 함)"; fi
# 가린 답 줄도 stub으로 남아(re·k 보존) 요청이 미답으로 되돌아 보이지 않는다
node -e '
  const vm=require("vm"),fs=require("fs"),w={};vm.runInNewContext(fs.readFileSync(process.argv[1],"utf8"),{window:w});
  const L=w.RELAY_DATA.lines.map(x=>JSON.parse(x));
  const st=L.find(l=>l.id==="C-main-20261129-0901");
  if(!st||st.re!=="A-main-20261129-0002-g"||st.k!=="done"||st.s!=="[가림]") process.exit(1);
  if(w.RELAY_DATA.lines.join("").includes("ghp_")) process.exit(2);
' "$TMP/view3/data.js" && ok || bad "view: 가린 답 줄 stub(re·k 보존)"
# --serve: 127.0.0.1 전용·Host 검사·무작위 경로 토큰·헤더·Ctrl+C 뒤 임시 폴더 없음(python3·curl 있을 때)
if command -v python3 >/dev/null && command -v curl >/dev/null; then
  VP=$((20000 + RANDOM % 20000)); mkdir -p "$TMP/vt"
  ( TMPDIR="$TMP/vt" RELAY_ME=A-main RELAY_CACHE="$TMP/cache/$SCEN/A-main" bash "$RELAY" view --serve "$VP" >"$TMP/serve.out" 2>&1 & echo $! > "$TMP/serve.pid" )
  for _ in $(seq 1 60); do grep -q '^relay view: http' "$TMP/serve.out" 2>/dev/null && curl -s -o /dev/null "http://127.0.0.1:$VP/x" && break; sleep 0.3; done
  VTOK=$(sed -n 's#^relay view: http://127.0.0.1:[0-9]*/\([0-9a-f]*\)/index.html.*#\1#p' "$TMP/serve.out")
  [ "${#VTOK}" = 24 ] && ok || bad "view --serve: 무작위 경로 토큰 안내 [$(cat "$TMP/serve.out")]"
  vc() { curl -s -o /dev/null -w '%{http_code}' "$@"; }
  [ "$(vc "http://127.0.0.1:$VP/$VTOK/index.html")" = 200 ] && ok || bad "view --serve: 토큰 경로 200"
  curl -s "http://127.0.0.1:$VP/$VTOK/data.js" | grep -q RELAY_DATA && ok || bad "view --serve: data.js"
  [ "$(vc "http://127.0.0.1:$VP/index.html")" = 404 ] && ok || bad "view --serve: 토큰 없는 경로 404"
  [ "$(vc "http://127.0.0.1:$VP/data.js")" = 404 ] && ok || bad "view --serve: 토큰 없는 data.js 404"
  [ "$(vc -H 'Host: evil.example' "http://127.0.0.1:$VP/$VTOK/data.js")" = 421 ] && ok || bad "view --serve: 위조 Host 거부"
  [ "$(vc -H "Host: evil.example:$VP" "http://127.0.0.1:$VP/$VTOK/data.js")" = 421 ] && ok || bad "view --serve: 위조 Host:포트 거부"
  [ "$(vc -H "Host: localhost:$VP" "http://127.0.0.1:$VP/$VTOK/index.html")" = 200 ] && ok || bad "view --serve: localhost Host 허용"
  [ "$(vc --path-as-is "http://127.0.0.1:$VP/$VTOK/../../etc/passwd")" = 404 ] && ok || bad "view --serve: 경로 탐색 404"
  [ "$(vc --path-as-is "http://127.0.0.1:$VP/$VTOK/%2e%2e/%2e%2e/etc/passwd")" = 404 ] && ok || bad "view --serve: 인코딩 경로 탐색 404"
  [ "$(vc --path-as-is "http://127.0.0.1:$VP/$VTOK/%00")" = 404 ] && ok || bad "view --serve: %00 경로 404"
  [ "$(vc --path-as-is "http://127.0.0.1:$VP/$VTOK/index.html%00.js")" = 404 ] && ok || bad "view --serve: %00 뒤 확장자 404"
  # 보기를 띄워 둔 동안에도 같은 작업 사본의 다른 명령이 막히지 않는다(잠금을 놓는다)
  OUT=$(RELAY_ME=A-main RELAY_CACHE="$TMP/cache/$SCEN/A-main" timeout 30 bash "$RELAY" inbox 2>&1); RC=$?
  [ "$RC" = 0 ] && ok || bad "view --serve 중 relay inbox rc=$RC $OUT"
  # 이미 쓰는 포트면 안내 없이 오류로 끝난다
  OUT=$(RELAY_ME=A-main RELAY_CACHE="$TMP/cache/$SCEN/A-main" timeout 30 bash "$RELAY" view --serve "$VP" 2>&1); RC=$?
  [ "$RC" = 3 ] && ! printf '%s' "$OUT" | grep -q '^relay view: http' && ok || bad "view --serve 포트 충돌: rc=$RC $OUT"
  [ "$(vc -X POST "http://127.0.0.1:$VP/$VTOK/index.html")" = 405 ] && ok || bad "view --serve: 쓰기 메서드 405"
  HD=$(curl -s -D - -o /dev/null "http://127.0.0.1:$VP/$VTOK/index.html" | tr -d '\r')
  for hdr in "content-security-policy: default-src 'self'" "x-frame-options: DENY" "x-content-type-options: nosniff" "referrer-policy: no-referrer" "cache-control: no-store"; do
    printf '%s\n' "$HD" | grep -qi "^$hdr" && ok || bad "view --serve: 헤더 $hdr"
  done
  # 127.0.0.1에만 바인드(다른 주소로는 안 열림 — 모든 인터페이스라면 아래 호스트 이름 주소로도 열린다)
  OTHER=$(hostname -I 2>/dev/null | awk '{print $1}')
  if [ -n "$OTHER" ] && [ "$OTHER" != 127.0.0.1 ]; then
    [ "$(curl -s -o /dev/null -m 2 -w '%{http_code}' -H "Host: 127.0.0.1:$VP" "http://$OTHER:$VP/$VTOK/index.html")" = 000 ] && ok || bad "view --serve: 127.0.0.1 밖에서 열림"
  fi
  # 끝내면(TERM — Ctrl+C와 같은 trap) 임시 폴더가 남지 않는다
  VPID=$(cat "$TMP/serve.pid"); kill "$VPID" 2>/dev/null
  for _ in $(seq 1 30); do kill -0 "$VPID" 2>/dev/null || break; sleep 0.2; done
  if [ -z "$(ls -A "$TMP/vt" 2>/dev/null)" ]; then ok; else bad "view --serve: 끝낸 뒤 임시 폴더가 남음 $(ls "$TMP/vt")"; fi
  [ "$(vc -m 2 "http://127.0.0.1:$VP/$VTOK/index.html")" = 000 ] && ok || bad "view --serve: 끝낸 뒤에도 응답"
fi
# 페이지(chromium): XSS 표본이 글자로만 보임 — playwright 없으면 건너뜀
if command -v node >/dev/null; then
  OUT=$(node "$ROOT/tools/relay/test/view-page-test.cjs" "$TMP/view1" ${VIEW_SHOT:+"$VIEW_SHOT"} 2>&1); RC=$?
  if [ "$RC" = 0 ]; then ok; elif [ "$RC" = 77 ]; then :; else bad "view 페이지 시험: $OUT"; fi
fi
