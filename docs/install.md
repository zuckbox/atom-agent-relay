# 설치

## 도구(git 모드·서버 모드 클라이언트)
필요: `bash`(4+ 권장), `git`, `awk`, `curl`(서버 모드), `coreutils`. 설치할 것은 없다 — 저장소를 받아 그대로 쓴다.
```bash
git clone <이 저장소> relay-kit && cd relay-kit
alias relay='bash tools/relay/relay'     # 선택
export RELAY_ME=A-main
relay help
```
다른 프로젝트에서 쓰려면 `tools/relay/`(`relay`·`relay.awk`·`target.conf`)와 `.claude/hooks/relay-start.sh`만 복사하면 된다.

## 서버(서버 모드를 쓸 때만)
필요: Rust 1.75+(`rustup`), C 컴파일러(SQLite를 번들로 빌드). 또는 Docker.
```bash
cargo build --release -p atom-relay            # target/release/atom-relay
./target/release/atom-relay serve --db ./relay.db --listen 127.0.0.1:8791
```
Docker/compose 배포는 [server-mode.md](server-mode.md).

## 확인
```bash
cargo test                                # 서버 시험
bash tools/relay/test/relay-test.sh       # 도구 시험(통과 N · 실패 0 이 마지막 줄)
bash tools/relay/kit-scan.sh .            # 비밀·내부 이름 점검
```
시험은 임시 폴더(`mktemp`)와 루프백 서버만 쓰고 끝나면 지운다(`RELAY_KEEP_TMP=1`이면 남긴다). 네트워크·키·계정이 필요 없다.

## Claude Code 훅(선택)
`.claude/settings.json`의 `SessionStart`(`resume|compact`) 훅이 `relay-start.sh`를 부른다. 이어받은 세션에 "미답 N건 + 감시 명령" 두 줄만 보인다(내용·토큰은 안 보임). `RELAY_ME`가 없으면 아무것도 안 한다.
