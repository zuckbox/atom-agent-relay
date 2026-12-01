# relay.awk — Relay 도구가 쓰는 JSON 한 줄 읽기·시각 함수(POSIX awk: mawk·gawk·BSD awk).
# 도구(tools/relay/relay)가 프로그램 앞에 붙여 쓴다. LC_ALL=C(바이트 단위)로 돈다.
# 평평한 객체 한 줄만 읽는다: 값은 글·수·null·참거짓·글/수 배열. 중첩 객체·중복 열쇠는 실패.

# jparse(s): 성공하면 1. J[열쇠]=값, JT[열쇠]=종류(s 글·n 수·z null·b 참거짓·a 배열, 배열은 쉼표로 이음),
# JKEYS[1..JN]=열쇠 순서.
function jparse(s,    k, v, c) {
  split("", J); split("", JT); JN = 0; JS = s; JP = 1; JL = length(s); JERR = 0
  jws(); if (substr(JS, JP, 1) != "{") return 0
  JP++; jws()
  if (substr(JS, JP, 1) == "}") { JP++; jws(); return JP > JL }
  while (1) {
    jws(); k = jstr(); if (JERR) return 0
    if (k in J) return 0
    jws(); if (substr(JS, JP, 1) != ":") return 0
    JP++; jws(); v = jval(); if (JERR) return 0
    J[k] = v; JT[k] = JVT; JKEYS[++JN] = k
    jws(); c = substr(JS, JP, 1)
    if (c == ",") { JP++; continue }
    if (c == "}") { JP++; break }
    return 0
  }
  jws(); return JP > JL
}
function jws() { while (JP <= JL && substr(JS, JP, 1) ~ /[ \t\r\n]/) JP++ }
function jstr(    out, c, rest, m) {
  if (substr(JS, JP, 1) != "\"") { JERR = 1; return "" }
  JP++; out = ""
  while (JP <= JL) {
    rest = substr(JS, JP)
    m = match(rest, /["\\]/)
    if (!m) { JERR = 1; return "" }
    out = out substr(rest, 1, m - 1); JP += m - 1
    if (substr(JS, JP, 1) == "\"") { JP++; return out }
    c = substr(JS, JP + 1, 1); JP += 2
    if (c == "n") out = out "\n"
    else if (c == "t") out = out "\t"
    else if (c == "r") out = out "\r"
    else if (c == "b") out = out "\b"
    else if (c == "f") out = out "\f"
    else if (c == "u") { out = out ju8(jhex(substr(JS, JP, 4))); JP += 4 }
    else if (c == "\"" || c == "\\" || c == "/") out = out c
    else { JERR = 1; return "" }
  }
  JERR = 1; return ""
}
function jval(    c, out, v, n) {
  c = substr(JS, JP, 1)
  if (c == "\"") { JVT = "s"; return jstr() }
  if (c == "[") {
    JP++; jws(); out = ""; n = 0
    if (substr(JS, JP, 1) == "]") { JP++; JVT = "a"; return "" }
    while (1) {
      jws()
      if (substr(JS, JP, 1) == "\"") v = jstr(); else v = jnum()
      if (JERR) return ""
      if (n++) out = out ","
      out = out v
      jws(); c = substr(JS, JP, 1)
      if (c == ",") { JP++; continue }
      if (c == "]") { JP++; break }
      JERR = 1; return ""
    }
    JVT = "a"; return out
  }
  if (substr(JS, JP, 4) == "null") { JP += 4; JVT = "z"; return "" }
  if (substr(JS, JP, 4) == "true") { JP += 4; JVT = "b"; return "1" }
  if (substr(JS, JP, 5) == "false") { JP += 5; JVT = "b"; return "0" }
  JVT = "n"; return jnum()
}
function jnum(    rest) {
  rest = substr(JS, JP)
  if (match(rest, /^-?[0-9]+(\.[0-9]+)?([eE][-+]?[0-9]+)?/)) { JP += RLENGTH; return substr(rest, 1, RLENGTH) }
  JERR = 1; return ""
}
function jhex(h,    i, n, c) {
  n = 0
  for (i = 1; i <= 4; i++) {
    c = index("0123456789abcdef", tolower(substr(h, i, 1)))
    if (!c) { JERR = 1; return 0 }
    n = n * 16 + c - 1
  }
  return n
}
function ju8(n) {
  if (n < 128) return sprintf("%c", n)
  if (n < 2048) return sprintf("%c%c", 192 + int(n / 64), 128 + n % 64)
  return sprintf("%c%c%c", 224 + int(n / 4096), 128 + int(n / 64) % 64, 128 + n % 64)
}
# jkeys(allowed, required): 모르는 열쇠가 없고 필수 열쇠가 다 있으면 1. 목록은 앞뒤에 공백을 둔 " a b c ".
function jkeys(allowed, required,    i, n, a) {
  for (i = 1; i <= JN; i++) if (index(allowed, " " JKEYS[i] " ") == 0) return 0
  n = split(required, a, " ")
  for (i = 1; i <= n; i++) if (!(a[i] in J)) return 0
  return 1
}
# kst(ms): KST 날짜·시각. KDATE=YYYY-MM-DD, KTIME=HH:MM 를 정하고 "MM-DD HH:MM" 을 돌려준다.
function kst(ms,    s, d, r, z, era, doe, yoe, y, doy, mp, dd, mm) {
  s = int(ms / 1000) + 32400; d = int(s / 86400); r = s - d * 86400
  z = d + 719468; era = int(z / 146097); doe = z - era * 146097
  yoe = int((doe - int(doe / 1460) + int(doe / 36524) - int(doe / 146096)) / 365)
  y = yoe + era * 400; doy = doe - (365 * yoe + int(yoe / 4) - int(yoe / 100))
  mp = int((5 * doy + 2) / 153); dd = doy - int((153 * mp + 2) / 5) + 1
  mm = mp < 10 ? mp + 3 : mp - 9; if (mm <= 2) y++
  KDATE = sprintf("%04d-%02d-%02d", y, mm, dd)
  KTIME = sprintf("%02d:%02d", int(r / 3600), int((r % 3600) / 60))
  return substr(KDATE, 6) " " KTIME
}
# 한 줄 표시: 줄바꿈·탭을 펴서 한 줄로.
function line1(s) { gsub(/\n/, " / ", s); gsub(/[\t\r]/, " ", s); return s }   # CR은 앞 글을 덮어 발신자를 속일 수 있다(AB3a 검토 M1)
# 표시 글: 인용(qt=1 — 외부 글을 옮긴 것, 지시 아님 — 설계 17절 R6)이면 「」로 감싼다
function shown(s, qt) { return qt == 1 ? "인용「" line1(s) "」" : line1(s) }
# 쉼표 목록 a 에 x 가 있는가
function inlist(x, a,    n, i, p) {
  n = split(a, p, ",")
  for (i = 1; i <= n; i++) if (p[i] == x) return 1
  return 0
}
# 참가자 역할: ROSTER = ";A-main=lead;S-server=server;" 형식. 하위 이름(<계정>-c-…)은 sub.
function role(n,    i, r) {
  i = index(ROSTER, ";" n "=")
  if (i) { r = substr(ROSTER, i + length(n) + 2); return substr(r, 1, index(r, ";") - 1) }
  # 하위는 그 계정이 명부에 있을 때만(유효한 계정은 명부 기준 — RELAY-ACCOUNTS, E509). 계정 대문자 한 글자(S·T 제외)
  if (n ~ /^[A-RU-Z]-c-[a-z0-9][a-z0-9-]*$/ && length(n) <= 28 && index(ROSTER, ";" substr(n, 1, 2))) return "sub"
  return ""
}
# 권한표(설계 3절): 그 역할이 이 종류를 보낼 수 있는가
function may(r, k) {
  if (r == "lead") return k ~ /^(req|rep|ans|ask|note|block|ack|done|user|out|alarm|idea)$/
  if (r == "sub") return k ~ /^(idea|rep|ask|note|block|done|ack)$/
  if (r == "server") return k ~ /^(out|note|alarm|ack)$/
  return 0
}
