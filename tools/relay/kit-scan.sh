#!/usr/bin/env bash
# Relay kit 비밀·내부 정보 점검(RELAY-KIT) — 내보낸 트리에 키·토큰·서버 주소·이메일·내부 호스트·경로가 있으면 실패.
#   bash tools/relay/kit-scan.sh <kit 폴더> [--denylist <파일>]     종료 0 = 깨끗, 1 = 걸림, 2 = 사용 오류
# - 이 점검기는 **공개 kit에 그대로 실린다**: 일반 규칙만 담고 프로젝트 고유 이름은 하나도 적지 않는다.
#   고유 이름 목록(금지 목록)은 main 전용 파일 tools/relay/kit/denylist.txt에서만 읽는다(kit에는 그 파일이 없다 — 있으면 --denylist로 줄 수 있다).
#   금지 목록 형식: 한 줄에 ERE 하나 / `!`로 시작하는 줄 = 걸린 글자 전체가 이것과 같으면 허용(앵커 ^$를 직접 적는다) / `~`로 시작하는 줄 = 낱말: 구분자(공백 . _ - / :)를 무시한 글에서도 찾는다(분리 표기 류) / `#` 주석.
# - 걸린 값은 출력하지 않는다(규칙 이름·파일·줄 번호만) — 점검 출력이 새 누출이 되지 않게.
# - 검사 대상: 모든 파일(바이너리는 그 자체로 거부 — UTF-16·gzip 포함, kit에 바이너리는 없다). 그리고 파일마다 변형을 다시 검사한다:
#   퍼센트 디코드·base64 디코드·이어 붙인 문자열 조각(쪼개 숨긴 값). python3가 필요하다(점검 도구 전용).
# - 허용은 모두 **앵커가 걸린 정확한 값·정확한 경로**다(가림 시험표의 가짜 시료 등).
# - KIT_ALLOW_EMAIL=<이메일> : 그 이메일 **정확히 하나**만 이메일 규칙에서 허용한다(첫 push 직전에 연락처 자리표시를 실제 값으로 바꾼 뒤에도 종료 0을 요구 — 눈으로 보는 단계를 대신). 다른 이메일은 그대로 걸린다.
set -uo pipefail
export LC_ALL=C
DIR="" DENY=""
while [ $# -gt 0 ]; do
  case $1 in
    --denylist) DENY=${2:-}; shift 2 || { echo "--denylist에 값 없음" >&2; exit 2; } ;;
    -*) echo "모르는 옵션: $1" >&2; exit 2 ;;
    *) [ -z "$DIR" ] && DIR=$1 || { echo "폴더는 하나만" >&2; exit 2; }; shift ;;
  esac
done
[ -d "$DIR" ] || { echo "사용: kit-scan.sh <kit 폴더> [--denylist <파일>]" >&2; exit 2; }
[ -z "$DENY" ] && [ -f "$(dirname "${BASH_SOURCE[0]}")/kit/denylist.txt" ] && DENY="$(dirname "${BASH_SOURCE[0]}")/kit/denylist.txt"
[ -z "$DENY" ] || [ -f "$DENY" ] || { echo "금지 목록 파일 없음" >&2; exit 2; }
command -v python3 >/dev/null || { echo "python3가 필요하다(디코드 변형 점검)" >&2; exit 2; }
DIR=$(cd "$DIR" && pwd)
DENY_ABS=""; [ -n "$DENY" ] && DENY_ABS=$(cd "$(dirname "$DENY")" && pwd)/$(basename "$DENY")
TMPV=$(mktemp -d "${TMPDIR:-/tmp}/kit-scan.XXXXXX"); trap 'rm -rf "$TMPV"' EXIT
fail=0

# 금지 목록 → 찾을 ERE 하나 + 허용 ERE 하나
DENY_RE="" DENY_ALLOW="" NORM_RE=""
if [ -n "$DENY_ABS" ]; then
  while IFS= read -r l; do
    case $l in
      ''|'#'*) ;;
      '!'*) DENY_ALLOW="${DENY_ALLOW:+$DENY_ALLOW|}${l#!}" ;;
      '~'*) DENY_RE="${DENY_RE:+$DENY_RE|}${l#\~}" ;;   # ~단어 = 일반 검사 + 구분자를 모두 무시한 글에서도 찾는다(파이썬이 정규화)
      '%'*|'='*) ;;                                    # %단어 = 구분자 무시 검사만 · =글자 = 정규화 글에서 지울 허용 글자(공개 이름 오탐 방지) — 파이썬이 읽는다
      *) DENY_RE="${DENY_RE:+$DENY_RE|}$l" ;;
    esac
  done < "$DENY_ABS"
fi

# 1) 파일 목록(.git·target 제외). 바이너리(크기 0 아닌데 텍스트가 아님)는 그 자체로 거부
mapfile -t ALL < <(cd "$DIR" && find . \( -path ./.git -o -path ./target \) -prune -o -type f -print | sort)
TEXT=()
# 바이너리 = NUL이 있거나 UTF-8이 아님(UTF-16·gzip·이미지 포함). 크기 0은 텍스트로 본다
mapfile -t BINS < <(python3 -I - "$DIR" "${ALL[@]}" <<'PY'
import sys, os
root, *files = sys.argv[1:]
for rel in files:
    try: b = open(os.path.join(root, rel), "rb").read()
    except Exception: print(rel); continue
    if not b: continue
    if b"\0" in b: print(rel); continue
    try: b.decode("utf-8")
    except UnicodeDecodeError: print(rel)
PY
)
declare -A ISBIN=()
for f in "${BINS[@]}"; do ISBIN[$f]=1; printf '걸림 [바이너리] %s:0\n' "$f"; fail=1; done
for f in "${ALL[@]}"; do [ -n "${ISBIN[$f]:-}" ] || TEXT+=("$f"); done

# scan <규칙> <정규식> <허용 ERE|''> <건너뛸 정확한 경로 ERE|''> <대상 루트> <파일 배열 이름> [플래그]
#   플래그: i = 찾기는 대소문자 무시 · A = 허용 검사도 대소문자 무시(기본은 구분) · P = 찾기에 PCRE(grep -P — 둘러보기가 필요한 규칙)
scan() {
  local name=$1 re=$2 allow=$3 skip=$4 root=$5 arr=$6 fl=${7:-} f ln m flags=-noE aq=-qE line
  [[ $fl == *P* ]] && flags=-noP
  [[ $fl == *i* ]] && flags=${flags}i
  [[ $fl == *A* ]] && aq=-qiE
  [ -z "$re" ] && return 0
  local -n files=$arr
  for f in "${files[@]}"; do
    [ -n "$skip" ] && [[ $f =~ $skip ]] && continue
    while IFS= read -r line; do
      ln=${line%%:*}; m=${line#*:}
      if [ -n "$allow" ] && grep $aq -- "$allow" <<<"$m"; then continue; fi
      printf '걸림 [%s] %s:%s\n' "$name" "$f" "$ln"; fail=1
    done < <(grep $flags -e "$re" "$root/$f" 2>/dev/null)
  done
}

EMAIL_RE='[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}'
EMAIL_OK='^git@github\.com$|@example\.(com|org|net)$|@[a-z0-9.-]+\.invalid$'
IP_RE='\b[0-9]{1,3}(\.[0-9]{1,3}){3}\b'
IP_OK='^(127\.0\.0\.1|0\.0\.0\.0|192\.0\.2\.[0-9]+|198\.51\.100\.[0-9]+|203\.0\.113\.[0-9]+)$'
V6_RE='(^|[^0-9A-Za-z:.])(([0-9A-Fa-f]{1,4}:){3,7}[0-9A-Fa-f]{1,4}|([0-9A-Fa-f]{1,4}:){1,6}:([0-9A-Fa-f]{1,4}:?){1,6}|::([0-9A-Fa-f]{1,4}:?){1,6})($|[^0-9A-Za-z:])'
V6_OK='^[^0-9A-Fa-f]?(::1|2001:db8[0-9A-Fa-f:]*)[^0-9A-Za-z:]?$|^[^0-9]*$'
HOSTOK='^profile\.dev$|(^|\.)(example\.(com|org|net)|github\.com|crates\.io|docs\.rs|caddyserver\.com|rust-lang\.org|rustup\.rs|docker\.com|git-scm\.com|w3\.org|tokio\.rs)$|\.invalid$|\.example$|^localhost$'
URL_RE='https?://[][A-Za-z0-9._-][]A-Za-z0-9.:_[-]*'
URL_OK='^https?://(127\.0\.0\.1|localhost|\[::1\]|[a-z0-9.-]+\.invalid|[a-z0-9.-]+\.example|(www\.|[a-z0-9.-]+\.)?example\.(com|org|net)|github\.com|crates\.io|docs\.rs|caddyserver\.com|www\.rust-lang\.org|doc\.rust-lang\.org|sh\.rustup\.rs|docs\.docker\.com|hub\.docker\.com|git-scm\.com|(www\.)?w3\.org|tokio\.rs)([:/]|$)|^https?://\[A-Za-z'
DOM_RE='\b[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.(com|net|org|io|kr|co|dev|app|cloud|ai|xyz|info|me|us|jp|cn|de|uk|eu|biz|tv)\b'
# 토큰 모양: 접두어 있는 토큰·JWT·키 대입. 가림 시험표의 가짜 시료는 **정확한 값**으로만 허용(앵커)
TOK_RE='rly_[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|AKIA[0-9A-Z]{16}|xox[abprs]-[A-Za-z0-9-]{10,}|sk-[A-Za-z0-9]{20,}|sk-(ant|proj)-[A-Za-z0-9_-]{10,}|eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]+|ssh-(rsa|ed25519|ecdsa)[a-z0-9-]* AAAA[A-Za-z0-9+/=]{20,}'
TOK_OK='^(AKIA0123456789ABCDEF|AKIAABCDEFGHIJKLMNOP|AKIAIOSFODNN7EXAMPLE|eyJhbGciOiJIUzI1NiJ9\.eyJzdWIiOiIxMjM0NTY3ODkwIn0\.sig|ghp_0123456789abcdefghijABCDEFGHIJ|ghp_ABCDEFGHIJKLMNOPQRSTUV|ghp_abcdefghijklmnop1234|ghp_abcdefghijklmnop1234567890|ghp_abcdefghijklmnopqrstuvwxyz|ghp_abcdefghijklmnopqrstuvwxyz0123456789|github_pat_0123456789abcdef_ABCDEF|github_pat_11ABCDEFG0123456789_abcdefghijk|rly_0123456789abcdef0123|rly_0123456789abcdefABCD|rly_proxy-fills-this|sk-abcdefghijklmnopqrstu|sk-ant-0123456789abcdefABCD|sk-ant-api03-abcdefghijklmnop|xoxb-0123456789-abcdef|xoxb-1234567890-abcdefghij|0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef)$'
# 키·비밀 대입(소문자·대소문자 섞임 포함, 값 16자 이상): 값이 안전한 자리표시 경로(/safe/…·/run/…·/data/… 등 알려진 꼴)·셸 기본값(:-./x)·시험표 가짜 시료 한 줄일 때만 허용
VAL='[A-Za-z0-9+/=_.~!@#%^&*-]'
ASG_RE="(?i)(key|token|secret|pass|passwd|password|pwd|credential|auth)[a-z0-9_]*[\"']?[ ]*(:=|=>|[:=])[ ]*[\"']?${VAL}{16,}"
# 비밀번호 꼴(특수문자·숫자 섞인 8자 이상 값도 — 짧은 값이라 숫자나 특수문자가 있을 때만)
PW_RE="(?i)(password|passwd|pwd|passphrase)[a-z0-9_]*[\"']?[ ]*(:=|=>|[:=])[ ]*[\"']?(?=[^ \"'<>\${}()]*[0-9!@#%^&*])[^ \"'<>\${}()]{8,}"
CLI_RE="(?i)--(api-?key|token|secret|pass|password|pwd|auth)[= ][\"']?${VAL}{12,}"
BEARER_RE='(?i)\b(bearer|basic)[ ]+[A-Za-z0-9._~+/=-]{16,}'
SPACE_RE='(?i)\b(password|passwd|secret|token|api_?key)[ ]+[A-Za-z0-9+/=_.~-]{16,}'
# 허용(대소문자 구분): 알려진 자리표시 경로(/safe/…·/run/…·/data/… 등)·셸 기본값(:-./x)·코드의 속성 접근(req.headers.x)·시험표 가짜 시료 한 줄
ASG_OK='[:=][ ]*["'"'"']?/(safe|run|data|out|k|etc|var|tmp|opt|usr|srv)/|[:=]-?\./[a-z0-9-]+$|[:=][ ]*["'"'"']?[a-z_]+(\.[a-z_]+)+$|^TOKEN: s3cr3t-value-here$|^password[:=] ?(\\n)?hunter2[A-Za-z0-9]*(\\n.*)?$|^Bearer (rly_proxy-fills-this|abcdef0123456789xyz|abcdefghijklmnop)$'
# 서명 키 모양(무작위 16진 64자): 시험표의 순서 나열 시료만 허용
HEX_RE='(?<![0-9A-Fa-f])([0-9A-Fa-f]{64}|[0-9A-Fa-f]{128})(?![0-9A-Fa-f])'   # 둘러보기로 경계 — 대문자·128자도, 시료 바로 옆에 붙은 진짜 키도 잡는다
HEX_OK='^0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef$'
# PEM 머리말: 가림 규칙을 정의·시험하는 정확한 파일에서만
PEM_RE='-{5}BEGIN [A-Z ]*(PRIVATE KEY|CERTIFICATE)'
PEM_SKIP='^\./(crates/atom-relay/src/rules\.rs|crates/atom-relay/tests/(forum|api|rules_table)\.rs|tools/relay/relay|tools/relay/test/relay-test\.sh)$'
SESS_RE='session_[0-9A-Za-z]{12,}|/hom[e]/[a-z]|/User[s]/[A-Za-z]|/roo[t]/'
SESS_OK='^session_(Zq7Xk2Vm9Lp4Rt6Yw1Bn3|01ABCDEFGHIJ)$'

ALLOW_ONE=""
if [ -n "${KIT_ALLOW_EMAIL:-}" ]; then
  [[ $KIT_ALLOW_EMAIL =~ ^[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}$ ]] || { echo "KIT_ALLOW_EMAIL 형식이 이메일이 아니다" >&2; exit 2; }
  ALLOW_ONE=$(printf '%s' "$KIT_ALLOW_EMAIL" | sed -E 's/[][\.^$*+?(){}|/-]/\\&/g')
  EMAIL_OK="$EMAIL_OK|^${ALLOW_ONE}$"
  ALLOW_DOM=$(printf '%s' "${KIT_ALLOW_EMAIL#*@}" | sed -E 's/[][\.^$*+?(){}|/-]/\\&/g')   # 그 이메일의 도메인 글자도 도메인 규칙에서 허용
  HOSTOK="$HOSTOK|^${ALLOW_DOM}$"
fi
run_rules() { # run_rules <루트> <배열 이름> <전체 규칙 1|토큰·이름만 0> <꼬리표>
  local root=$1 arr=$2 full=$3 tag=$4
  scan "고유이름$tag" "$DENY_RE" "$DENY_ALLOW" '' "$root" "$arr" iA
  scan "토큰모양$tag" "$TOK_RE" "$TOK_OK" '' "$root" "$arr"
  scan "키대입$tag" "$ASG_RE" "$ASG_OK" '' "$root" "$arr" P
  scan "키대입$tag" "$PW_RE" "$ASG_OK" '' "$root" "$arr" P
  scan "키대입$tag" "$CLI_RE" "$ASG_OK" '' "$root" "$arr" P
  scan "키대입$tag" "$BEARER_RE" "$ASG_OK" '' "$root" "$arr" P
  scan "키대입$tag" "$SPACE_RE" "$ASG_OK" '' "$root" "$arr" P
  scan "키모양(16진64)$tag" "$HEX_RE" "$HEX_OK" '^\./Cargo\.lock$' "$root" "$arr" P
  [ "$full" = 1 ] || return 0
  scan "이메일$tag" "$EMAIL_RE" "$EMAIL_OK" '' "$root" "$arr"
  scan "서버IP$tag" "$IP_RE" "$IP_OK" '^\./Cargo\.lock$' "$root" "$arr"
  scan "IPv6$tag" "$V6_RE" "$V6_OK" '^\./Cargo\.lock$' "$root" "$arr"
  scan "호스트$tag" "$URL_RE" "$URL_OK" '^\./Cargo\.lock$' "$root" "$arr"
  # 맨 도메인(http:// 없이): 걸린 글자가 허용 도메인으로 끝나지 않으면 걸림
  scan "도메인$tag" "$DOM_RE" "$HOSTOK" '^\./Cargo\.lock$|\.rs$' "$root" "$arr" iA   # .rs는 필드 접근이 도메인 모양 — .rs는 문자열·주석만 따로(rsstr 변형), URL 규칙은 .rs에도 적용
  scan "비밀키블록$tag" "$PEM_RE" '' "$PEM_SKIP" "$root" "$arr"
  scan "경로·세션ID$tag" "$SESS_RE" "$SESS_OK" '' "$root" "$arr"
}
run_rules "$DIR" TEXT 1 ""

# 2) 변형 점검: 원본과 같은 상대 경로에 변형 파일을 만들어 같은 규칙으로 다시 본다(줄 번호는 변형 파일 기준)
#    url = 퍼센트 디코드 · b64 = base64로 읽히는 낱말 디코드(8자 이상) · join = 이어 붙인 문자열 · rsstr = .rs의 문자열·주석만(여러 줄·raw 포함)
#    norm = 구분자(영문자·숫자·한글 이외 전부 — 공백·쉼표·가운뎃점·폭 없는 공백 포함)를 지운 소문자 NFKC 글
python3 -I - "$DIR" "$TMPV" "$DENY_ABS" "${TEXT[@]}" <<'PY'
import sys, os, re, base64, unicodedata, urllib.parse
root, out, deny, *files = sys.argv[1:]
def w(kind, rel, data):
    p = os.path.join(out, kind, rel)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    open(p, "w", encoding="utf-8", errors="replace").write(data)
# 동형 글자 축약: 라틴과 모양이 같은 키릴·그리스 글자(소문자 기준 — 먼저 lower()). 표는 일부러 보수적(모양이 거의 같은 것만)
HOMO = {}
for a, b in zip("\u0430\u0435\u043e\u0440\u0441\u0443\u0445\u0456\u0458\u043a\u043c\u043d\u0442\u0432\u0455\u0501\u04bb\u0437\u0433",
                "aeopcyxijkmhtbsdhzr"):
    HOMO[ord(a)] = b                       # 키릴: а е о р с у х і ј к м н т в ѕ ԁ һ з г
for a, b in zip("\u03b1\u03b5\u03bf\u03c1\u03bd\u03b9\u03ba\u03c4\u03c5\u03c7\u03c9\u03b2\u03b7\u03bc\u03b3",
                "aeopviktuxwbnmy"):
    HOMO[ord(a)] = b                       # 그리스: α ε ο ρ ν ι κ τ υ χ ω β η μ γ
def nz(t):
    t = unicodedata.normalize("NFKD", t)                                  # é → e + ´ , 전각·호환 문자 풀기
    t = "".join(c for c in t if unicodedata.category(c) != "Mn")          # 결합 문자 제거
    t = unicodedata.normalize("NFC", t).lower().translate(HOMO)           # 한글 자모 재결합, 동형 글자 축약
    return re.sub(r"[^0-9a-z가-힣\n]", "", t)
norm_words, norm_allow = [], []
if deny:
    for line in open(deny, encoding="utf-8"):
        line = line.rstrip("\n")
        if line[:1] in ("~", "%"):
            x = nz(line[1:])
            if x: norm_words.append(re.escape(x))
        elif line[:1] == "=":
            x = nz(line[1:])
            if x: norm_allow.append(x)
open(os.path.join(out, "norm_re"), "w", encoding="utf-8").write("|".join(norm_words))
B64 = re.compile(r"[A-Za-z0-9+/_-]{8,}={0,2}")
# .rs 토큰: 문자 리터럴·raw 문자열·일반 문자열·주석(줄·블록)을 앞에서부터 하나씩
RS = re.compile(r"'(?:\\.|[^'\\\n])'|r(#*)\".*?\"\1|\"(?:[^\"\\]|\\.)*\"|//[^\n]*|/\*.*?\*/", re.S)
def rs_text(s):
    keep = []
    last = 0
    res = []
    for m in RS.finditer(s):
        tok = m.group(0)
        res.append(re.sub(r"[^\n]", " ", s[last:m.start()]))
        if tok.startswith("'") and len(tok) <= 4:   # 문자 리터럴 — 글로 보지 않는다
            res.append(re.sub(r"[^\n]", " ", tok))
        else:
            res.append(tok)
        last = m.end()
    res.append(re.sub(r"[^\n]", " ", s[last:]))
    return "".join(res)
for rel in files:
    if rel.endswith("Cargo.lock"): continue
    try: s = open(os.path.join(root, rel), encoding="utf-8", errors="replace").read()
    except Exception: continue
    if re.search(r"%[0-9A-Fa-f]{2}", s): w("url", rel, urllib.parse.unquote(s))
    dec = []
    for m in B64.findall(s):
        for fn in (base64.b64decode, base64.urlsafe_b64decode):
            try:
                raw = fn(m + "=" * (-len(m) % 4)); t = raw.decode("utf-8")
            except Exception: continue
            if t and all(c.isprintable() or c in "\n\t" for c in t): dec.append(t); break
    if dec: w("b64", rel, "\n".join(dec))
    if rel.endswith(".rs"): w("rsstr", rel, rs_text(s))
    if norm_words:
        n = nz(s)
        for x in norm_allow: n = n.replace(x, "")
        w("norm", rel, n)
    j = re.sub(r"\\\n\s*", "", s)
    j = re.sub(r"[\"'`]\s*\+\s*[\"'`]|[\"'`][\"'`]", "", j)
    if j != s: w("join", rel, j.replace(";", "\n"))
PY
NORM_RE=$(cat "$TMPV/norm_re" 2>/dev/null || true)
for kind in url b64 join rsstr norm; do
  [ -d "$TMPV/$kind" ] || continue
  mapfile -t VF < <(cd "$TMPV/$kind" && find . -type f | sort)
  case $kind in
    rsstr) scan "도메인(.rs 문자열·주석)" "$DOM_RE" "$HOSTOK" '' "$TMPV/$kind" VF iA ;;
    norm) scan "고유이름(구분자 무시)" "$NORM_RE" "" '' "$TMPV/$kind" VF i ;;
    url|b64) run_rules "$TMPV/$kind" VF 1 "(디코드:$kind)" ;;
    join) run_rules "$TMPV/$kind" VF 0 "(디코드:$kind)" ;;
  esac
done

# 3) 비밀 파일 이름
for f in "${ALL[@]}"; do
  b=${f##*/}
  case $b in
    .env.example) ;;
    .env|.env.*|.git-credentials|.netrc|.npmrc|*.pem|*.key|*.p12|*.pfx|*.jks|*.keystore|id_*|known_hosts|credentials*|*.db|*.sqlite|*.sqlite3|*.db-wal|*.db-shm)
      printf '걸림 [비밀파일] %s:0\n' "$f"; fail=1 ;;
  esac
  case $f in */secrets-relay/*|*/tokens/*) printf '걸림 [비밀파일] %s:0\n' "$f"; fail=1 ;; esac
done
[ "$fail" = 0 ] && echo "kit-scan 깨끗 (파일 ${#ALL[@]}개${DENY_ABS:+, 금지 목록 적용})"
exit $fail
