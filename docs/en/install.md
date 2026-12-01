# Install

## Tool (git mode and server-mode client)
Requires `bash` (4+ recommended), `git`, `awk`, `curl` (server mode), coreutils. Nothing to install — clone and use.
```bash
git clone <this repo> relay-kit && cd relay-kit
alias relay='bash tools/relay/relay'
export RELAY_ME=A-main
relay help
```
To use it in another project copy `tools/relay/` (`relay`, `relay.awk`, `target.conf`) and `.claude/hooks/relay-start.sh`.

## Server (only for server mode)
Requires Rust 1.75+ and a C compiler (SQLite is bundled), or Docker.
```bash
cargo build --release -p atom-relay
./target/release/atom-relay serve --db ./relay.db --listen 127.0.0.1:8791
```
Docker/compose deployment: [server-mode.md](server-mode.md).

## Verify
```bash
cargo test
bash tools/relay/test/relay-test.sh      # last line: pass N · fail 0
bash tools/relay/kit-scan.sh .
```
Tests use `mktemp` folders and a loopback server only (`RELAY_KEEP_TMP=1` keeps them); no network, keys or accounts needed.

## Claude Code hook (optional)
`.claude/settings.json` registers a `SessionStart` (`resume|compact`) hook that runs `relay-start.sh`; a resumed session sees two lines: unanswered count + the watch command (never message bodies or tokens). Without `RELAY_ME` it does nothing.
