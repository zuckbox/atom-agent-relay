#!/usr/bin/env bash
# kit-scan.sh 시험 — 깨끗한 트리는 통과, 규칙마다 심은 값은 걸리고 출력에 값이 찍히지 않는다.
#   bash tools/relay/test/kit-scan-test.sh        (RELAY_KEEP_TMP=1 이면 임시 폴더를 남긴다)
# 심는 값은 변수 두 조각을 런타임에 이어 만든다. 따옴표 이어 붙이기는 점검기의 "이어 붙인 문자열" 변형이 되살려 이 파일이 걸린다(의도한 동작).
set -uo pipefail
export LC_ALL=C
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
SCAN_BIN="$ROOT/tools/relay/kit-scan.sh"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/kit-scan-test.XXXXXX")
cleanup() { if [ "${RELAY_KEEP_TMP:-}" = 1 ]; then echo "임시 폴더 남김: $TMP"; else rm -rf "$TMP"; fi; }
trap cleanup EXIT
pass=0; fail=0
ok() { pass=$((pass + 1)); }
bad() { fail=$((fail + 1)); printf '실패: %s\n' "$*"; }

# 시험용 금지 목록(가짜 이름 — 실제 목록은 main 전용 파일)
BAN=zzbanned
# 형식: ~낱말(일반+구분자 무시) · %낱말(구분자 무시만) · =허용 글자(정규화 글에서 지움) · !허용 정규식(일반 검사)
printf '%s\n' "# 시험용" "~$BAN" '%qqname' 'qqname(/[A-Za-z0-9._-]+)?' '!^qqname/public-repo(\.git)?$' '=qqname/public-repo' '~wxyz-hq' '~가나다라' > "$TMP/deny.txt"
SCAN() { bash "$SCAN_BIN" "$TMP/t" --denylist "$TMP/deny.txt" 2>&1; }
fresh() { rm -rf "$TMP/t"; mkdir -p "$TMP/t/src"; printf 'fn main() {}\n# 예시 https://relay.example.com 127.0.0.1 git@github.com:OWNER/REPO.git x@example.com\n' > "$TMP/t/src/a.rs"; }
# plant <규칙 이름> <파일 이름> <내용> — 심고 점검: 종료 1·규칙 이름이 출력에 있고·심은 값은 출력에 없어야 한다
plant() {
  local rule=$1 file=$2 body=$3
  fresh; mkdir -p "$(dirname "$TMP/t/$file")"; printf '%s\n' "$body" > "$TMP/t/$file"
  OUT=$(SCAN); RC=$?
  [ "$RC" = 1 ] && ok || bad "$rule: 종료 1 기대, $RC — $OUT"
  grep -qF "[$rule]" <<<"$OUT" && ok || bad "$rule: 출력에 규칙 이름 없음 — $OUT"
  if grep -qF -- "$body" <<<"$OUT"; then bad "$rule: 출력에 심은 값이 찍힘"; else ok; fi
}

fresh; OUT=$(SCAN); RC=$?
[ "$RC" = 0 ] && grep -q "깨끗" <<<"$OUT" && ok || bad "깨끗한 트리: $RC $OUT"
OUT=$(bash "$SCAN_BIN" "$TMP/없는폴더" 2>&1); [ $? = 2 ] && ok || bad "없는 폴더는 종료 2"
OUT=$(bash "$SCAN_BIN" 2>&1); [ $? = 2 ] && ok || bad "인자 없음은 종료 2"
OUT=$(bash "$SCAN_BIN" "$TMP/t" --denylist "$TMP/없는목록" 2>&1); [ $? = 2 ] && ok || bad "없는 금지 목록 파일은 종료 2"

# 조각(런타임에 이어 붙인다)
Q1=qq; Q2=name; U=someone; DT=com; DT2=io; O3=30.40; H64=$(printf '%064d' 0 | tr 0 7); H8=a1b2c3d4
SV=Xk9Qm2Vz8Lp4Rt6Yw1Bn3; KY=KEY; WD=WORD; KY2=key; TK=token; PW=password; FL=FILE; DOT=.; WD2=word; HP=https; ZZ=Z; P=p; I=I; T3=t; J=j; SIG=abc123; ATE=ATE; ME=me; ION=ion; HX=${SV}Cd5Fg7

plant 고유이름 notes.md "소속 $BAN 서버"
plant 고유이름 notes.md "repo at ${Q1}${Q2}/x here"
plant 이메일 notes.md "contact: ${U}@corp-mail-x.${DT}"
plant 서버IP deploy/h.txt "host 10.20.${O3} up"
plant 서버IP deploy/h.txt "ssh root@52.78.${O3}"
plant 호스트 notes.md "see ${HP}://relay.real-corp.${DT2}/relay/v1"
plant IPv6 notes.md "addr 2a01:4f8:${O3/./:}:1:2"
plant 도메인 deploy/Caddyfile "relay.real-corp.${DT2} {"
plant 토큰모양 notes.md "t=rly_${H64}"
plant 토큰모양 notes.md "t=rly_${H8}"
plant 토큰모양 notes.md "t=gh${P}_${HX}"
plant 토큰모양 notes.md "AK${I}A7Q2W9E4R6T8Y1U3I5O"
plant 토큰모양 notes.md "k=sk-an${T3}-api03-Xk9Qm2Vz8Lp4Rt6Yw1"
plant 토큰모양 notes.md "k=sk-pro${J}-${SV}"
plant 토큰모양 notes.md "j=eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiI5OTk5OTk5In0.${SIG}"
plant 키대입 conf.txt "API_${KY}=${SV}"
plant 키대입 conf.txt "PASS${WD}: hunter2hunter2hunter2"
plant 비밀키블록 deploy/k.txt "-----BEGIN OPENSSH PRIV${ATE} KEY-----"
plant 경로·세션ID notes.md "dir /ho${ME}/alice/x"
plant 경로·세션ID notes.md "id sess${ION}_Ab9Cd8Ef7Gh6Ij5Kl4Mn3"
plant 바이너리 data.bin "$(printf '\001\002\003\377\376 binary')"
plant 비밀파일 deploy/secrets-relay/relay_deploy_key "ZqQz"
for nm in id.pem .env .env.prod .git-credentials .netrc a.p12 a.pfx id_ed25519 relay.db x.sqlite tokens/a-lead; do plant 비밀파일 "$nm" "ZqQz"; done
# 디코드 변형: 퍼센트 인코딩·base64·문자열 이어 붙임으로 숨긴 값
plant "고유이름(디코드:url)" notes.md "see %7a%7a%62%61%6e%6e%65%64 here"
plant "고유이름(디코드:b64)" notes.md "blob $(printf '%s' "contact ${BAN}-support-team" | base64 | tr -d '\n')"
plant "토큰모양(디코드:join)" notes.md "t=\"gh${P}_\"\"${HX}\""
plant "고유이름(디코드:join)" notes.md "n=\"zzban\" + \"ned\""
# 허용: 정확한 가짜 시료·공개 주소·예시 값은 통과, 한 글자만 달라도 걸림
fresh; printf 'x ghp_abcdefghijklmnopqrstuvwxyz y\n see qqname/public-repo <CONTACT_EMAIL> relay.example.com 127.0.0.1 [::1] 203.0.113.9 2001:db8::1\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "정확한 시료·공개 주소는 허용: $OUT"
plant 토큰모양 notes.md "x gh${P}_abcdefghijklmnopqrstuvwxy${ZZ} y"
plant 고유이름 notes.md "https://github.com/${Q1}${Q2}/other-repo"
# 금지 목록이 없으면 이름 규칙은 건너뛴다(공개 kit — 점검기 자신에는 이름이 없다)
fresh; printf '소속 %s\n' "$BAN" > "$TMP/t/notes.md"
OUT=$(bash "$SCAN_BIN" "$TMP/t" 2>&1); [ $? = 0 ] && ok || bad "금지 목록 없이는 이름 규칙 없음: $OUT"
# L-c 잔여 미탐: 소문자·섞인 대입, /로 시작하는 값 허용 좁힘, .rs 문자열 속 맨 도메인(필드 접근은 통과), 서명 키 모양 16진 64자, 구분자로 쪼갠 금지 이름
plant 키대입 conf.txt "api_${KY2}=${SV}"
plant 키대입 conf.txt "Pass${WD2}: 'hunter2hunter2hunter2'"
plant 키대입 conf.txt "my_${KY2}: ${SV}Cd5"
plant 키대입 conf.txt "TOKEN_${FL}=/${SV}Cd5Fg7"
fresh; printf 'RELAY_TOKEN_FILE=/safe/path/a-lead\n x=${RELAY_SECRETS_DIR:-./secrets-relay}\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "알려진 자리표시 경로 대입은 허용: $OUT"
plant "도메인(.rs 문자열·주석)" src/b.rs "let u = \"relay.real-corp.${DT2}\";"
fresh; printf 'let a = h%sapp.clone(); let m = q%sme; let s = "hello";\n' "$DOT" "$DOT" > "$TMP/t/src/c.rs"
OUT=$(SCAN); [ $? = 0 ] && ok || bad ".rs 필드 접근은 도메인이 아니다: $OUT"
plant "키모양(16진64)" notes.md "k=$(printf '%032d' 0 | tr 0 a)$(printf '%032d' 0 | tr 0 7)"
plant "키모양(16진64)" notes.md "key $(printf 'a1b2c3d4%.0s' 1 2 3 4 5 6 7 8)"
fresh; printf 'sha 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef ok\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "순서 나열 16진 시료는 허용: $OUT"
plant "고유이름(구분자 무시)" notes.md "소속 zz-ban.ned 서버"
plant "고유이름(구분자 무시)" notes.md "소속 ZZ BAN NED 서버"
# ── RELAY-KIT-3 ─────────────────────────────────────────────────────────────────
# M-1 구분자 무시 검사: 영문자·숫자·한글 이외 전부(공백·쉼표·가운뎃점·폭 없는 공백)·패턴 쪽 구분자·NFKC·허용 이름 오탐
ZW=$(printf '\342\200\213')        # U+200B 폭 없는 공백
MD=$(printf '\302\267')            # U+00B7 가운뎃점
FW=$(printf '\357\275\227\357\275\230\357\275\231\357\275\232')   # 전각 wxyz
for v in "qq-name" "qq name" "qq_name" "qq${MD}name" "qq,name" "qq|name" "qq${ZW}name" "QQ NAME" "q.q.n.a.m.e"; do
  plant "고유이름(구분자 무시)" notes.md "x ${v} y"
done
for v in "wxyz_hq" "wxyzhq" "wxyz hq" "WXYZ-HQ" "${FW}-hq" "wxyz${ZW}hq"; do
  plant "고유이름(구분자 무시)" notes.md "x ${v} y"      # 패턴 쪽(wxyz-hq)의 구분자도 지워 비교
done
plant "고유이름(구분자 무시)" notes.md "가 나 다 라"
plant "고유이름(구분자 무시)" notes.md "가${MD}나${MD}다${MD}라"
fresh; printf 'see qqname/public-repo and qq name / public repo here\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "공개 이름(허용 글자)은 구분자를 바꿔도 허용: $OUT"
plant "고유이름" notes.md "see qqname/other-repo"
# KIT-4 L-1: 악센트(결합 문자)·분해형·키릴·그리스 동형 글자로 위장한 이름 — NFKD→결합 문자 제거→NFC→동형 글자 축약
AC=$(printf '\303\241')                  # á (U+00E1)
AD=$(printf 'a\314\201')                 # a + U+0301 (분해형)
CYA=$(printf '\320\260')                 # 키릴 а (U+0430)
CYE=$(printf '\320\265')                 # 키릴 е (U+0435)
GRA=$(printf '\316\261')                 # 그리스 α (U+03B1)
CYX=$(printf '\321\205')                 # 키릴 х (U+0445)
for v in "zzb${AC}nned" "zzb${AD}nned" "zzb${CYA}nned" "zzbann${CYE}d" "zzb${GRA}nned" "ZZB${CYA}NNED" "zz b${CYA} nn${CYE}d"; do
  plant "고유이름(구분자 무시)" notes.md "x ${v} y"
done
plant "고유이름(구분자 무시)" notes.md "x w${CYX}yz-hq y"       # 패턴 쪽(wxyz-hq)도 같은 정규화
fresh; printf '한글 가나다 마라 문장과 café résumé naïve Ελλάδα Привет мир 정상 글\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "정상 악센트·그리스·키릴·한글 문장은 통과(오탐 없음): $OUT"
# KIT-4 L-3: 공개 이름의 .git 꼴 허용(정확 일치만)
fresh; printf 'git clone qqname/public-repo.git and qqname/public-repo\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "공개 이름 .git 꼴 허용: $OUT"
plant "고유이름" notes.md "x qqname/public-repo.gitx y"
# L-1 16진 64·128자: 대문자·128자·허용 시료 바로 옆(붙은·떨어진) 실제 키
SAMP=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
R64=$(printf '%032d' 0 | tr 0 7)$(printf '%032d' 0 | tr 0 e)
plant "키모양(16진64)" notes.md "k=$(printf '%032d' 0 | tr 0 A)$(printf '%032d' 0 | tr 0 7)"
plant "키모양(16진64)" notes.md "k=$(printf '%064d' 0 | tr 0 a)$(printf '%064d' 0 | tr 0 7)"
plant "키모양(16진64)" notes.md "k=${SAMP}${R64}"
plant "키모양(16진64)" notes.md "k=${SAMP} ${R64}"
plant "키모양(16진64)" notes.md "k=${R64}${SAMP}"
fresh; printf 'sha %s ok\n' "$SAMP" > "$TMP/t/ok.md"; OUT=$(SCAN); [ $? = 0 ] && ok || bad "허용 시료 하나만 있는 줄은 통과: $OUT"
# L-2 키대입 허용은 대소문자를 구분한다
plant 키대입 conf.txt "TOKEN_${FL}=/Safe/${SV}"
plant 키대입 conf.txt "${TK}: s3cr3t-value-here"
plant 키대입 conf.txt "Pass${WD2}: Hunter2hunter2xx"
# L-3 넓힌 꼴: Authorization Bearer·*_PASS=·:=·=>·--token 값·공백 구분·특수문자 비밀번호
plant 키대입 conf.txt "Authorization: Bearer ${SV}"
plant 키대입 conf.txt "DB_PASS=${SV}"
plant 키대입 conf.txt "token := \"${SV}\""
plant 키대입 conf.txt "'secret' => '${SV}'"
plant 키대입 run.sh "tool --${TK} Xk9Qm2Vz8Lp4Rt6"
plant 키대입 run.sh "tool --${PW}=Xk9Qm2Vz8Lp4Rt6"
plant 키대입 conf.txt "secret ${SV}"
plant 키대입 conf.txt "pwd = \"P@ssw0rd!\""
plant 키대입 conf.txt "PASS${WD}=Tr0ub4dor&3"
fresh; printf 'auth: req.headers.authorization\n bypass=1 the token must be rotated\n TOKEN_FILE=/safe/path/a-lead\n Authorization: Bearer <token>\n' > "$TMP/t/ok.md"
OUT=$(SCAN); [ $? = 0 ] && ok || bad "코드 속성 접근·산문·자리표시는 통과: $OUT"
# L-4 .rs 주석(//·///·/* */)·여러 줄 문자열·raw 문자열 속 맨 도메인, 필드 접근·문자 리터럴은 통과
plant "도메인(.rs 문자열·주석)" src/b.rs "// see relay.real-corp.${DT2}"
plant "도메인(.rs 문자열·주석)" src/b.rs "/// docs at x.real-corp.${DT}"
plant "도메인(.rs 문자열·주석)" src/b.rs "let u = \"first line
relay.real-corp.${DT2} second\";"
plant "도메인(.rs 문자열·주석)" src/b.rs "/* block
relay.real-corp.${DT2} */"
plant "도메인(.rs 문자열·주석)" src/b.rs "let r = r#\"raw relay.real-corp.${DT2}\"#;"
fresh; printf "let q = '\"'; let a = h%sapp.clone(); // fine\nlet s = \"x\"; let m = q%sme;\n" "$DOT" "$DOT" > "$TMP/t/src/c.rs"
OUT=$(SCAN); [ $? = 0 ] && ok || bad ".rs 문자 리터럴('\"')·필드 접근은 통과: $OUT"
# L-5 짧은 base64(8자+)도 디코드: 12자 이름 인코딩
plant "고유이름(디코드:b64)" notes.md "id $(printf '%s' "$BAN" | base64)"
plant "고유이름(디코드:b64)" notes.md "id $(printf '%s' "$BAN" | base64 | tr '+/' '-_' | tr -d '=')"
# KIT_ALLOW_EMAIL: 그 이메일 하나만 허용(정확 일치), 다른 이메일·형식 오류·정규식 문자는 걸림/거부
EM="${U}@corp-mail-x.${DT}"
fresh; printf 'mail %s\n' "$EM" > "$TMP/t/c.md"
OUT=$(KIT_ALLOW_EMAIL="$EM" SCAN); [ $? = 0 ] && ok || bad "KIT_ALLOW_EMAIL 정확 일치는 허용: $OUT"
OUT=$(SCAN); [ $? = 1 ] && ok || bad "KIT_ALLOW_EMAIL 없으면 걸림"
printf 'mail %s and other@corp-mail-y.%s\n' "$EM" "$DT" > "$TMP/t/c.md"
OUT=$(KIT_ALLOW_EMAIL="$EM" SCAN); [ $? = 1 ] && ok || bad "다른 이메일은 여전히 걸림: $OUT"
printf 'mail %s\n' "xx${EM}" > "$TMP/t/c.md"
OUT=$(KIT_ALLOW_EMAIL="$EM" SCAN); [ $? = 1 ] && ok || bad "앞뒤가 붙은 다른 이메일은 걸림"
OUT=$(KIT_ALLOW_EMAIL='not-an-email' SCAN); [ $? = 2 ] && ok || bad "형식이 이메일이 아니면 종료 2"
OUT=$(KIT_ALLOW_EMAIL="a.b@corp-mail-x.${DT}" SCAN); printf 'mail %s\n' "axb@corp-mail-x.${DT}" > "$TMP/t/c.md"
OUT=$(KIT_ALLOW_EMAIL="a.b@corp-mail-x.${DT}" SCAN); [ $? = 1 ] && ok || bad "점(.)은 정규식이 아니라 글자 그대로"
# 출력은 값 없이 파일:줄만
plant 이메일 a/b.txt "who: ne${I}ver@leaked-corp.${DT}"
grep -q 'a/b.txt:1' <<<"$OUT" && ok || bad "출력은 파일:줄을 보인다 — $OUT"
# 점검기 자신에 고유 이름이 없다(공개 kit에 그대로 실린다) — main에서는 실제 금지 목록으로 확인
REAL="$ROOT/tools/relay/kit/denylist.txt"
if [ -f "$REAL" ]; then
  D=$(grep -vE '^(#|!|$)' "$REAL" | sed 's/^~//' | paste -sd'|')
  if grep -qiE "$D" "$SCAN_BIN"; then bad "점검기에 금지 목록의 이름이 있다"; else ok; fi
fi

printf 'kit-scan 시험: 통과 %d · 실패 %d\n' "$pass" "$fail"
[ "$fail" = 0 ]
