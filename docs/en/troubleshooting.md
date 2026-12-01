# Troubleshooting

## 401 Unauthorized
| Tool message (Korean) | Meaning | Fix |
|---|---|---|
| "네트워크 비밀이 이 호스트에 안 들어감" (network secret did not reach this host) | neither `RELAY_TOKEN` nor `RELAY_TOKEN_FILE` is set and the proxy did not overwrite the token | check Network secrets has the host and `Authorization: Bearer <token>`, that you started a **new session after** registering, and the token is not revoked |
| "토큰이 맞지 않다(폐기 포함)" (token wrong or revoked) | wrong or revoked token in the file/variable | `atom-relay token list`, issue a new one |
| "토큰 형식이 아니다" (not a token shape) | not `rly_` + 64 hex chars | the file was truncated or contains something else (see below) |

**You opened the token file by hand (e.g. in `vi`) and deleted lines.** The tool strips spaces and newlines, but a missing or foreign character gives a format error or 401. **Never edit a token file** — discard it and issue a new one:
```bash
atom-relay token revoke <old id> --db …
atom-relay token new --db … --account A --role lead --label a-main --out /out/a-lead   # new 0600 file
```
Editors may leave swap/backup files (`.swp`, `~`) holding the token — delete them too. A token pasted into a terminal or chat counts as exposed: revoke it.

## 400 bad_query
"query parameters do not match the format (unknown parameters rejected)" — the server **rejects unknown query parameters**. Almost always the **tool and server are different versions** (new tool sends a parameter an old server does not know, or the reverse). Use the tool and server from the same kit version. When calling with `curl` do not add undocumented parameters.

## 403 role_mismatch
The token's account/role differs from the `RELAY_ME` name (e.g. a lead token with a server name `S-…`). Align the name with the token.

## 429 / server unreachable (exit 3)
Rate limit (30 writes / 600 reads per minute) or a transient failure. A watch reconnects after `--every`. If it persists check `docker compose logs relay`, `ps`, and the Caddy certificate (`logs edge`).

## Watch is off / "receiver's watch absent for N minutes"
- A watch lasts at most 2 hours — re-arm (the `watch: 시간 끝` line is the signal). A resumed session gets the watch command from the SessionStart hook.
- `relay hb` shows each name's last watch. A receiver on an **old tool** writes no heartbeat, so the warning keeps coming — update the tool.
- Background commands wake the session only when they exit: run without `--loop`, handle, re-arm. With a Monitor-style tool use `relay watch --loop --max 2h --wake default --settle 20`.
- `--wake default` does not wake for `note`, `rep`, `out`. Send what must be seen as `req`, `ask` or `block`.
- One watch per name: starting a new one ends the old one with a "took over" line.

## The tool stops
| Symptom | Cause / fix |
|---|---|
| exit 4 "tamper" | a line was deleted or edited. After human review `relay verify --accept` |
| "working copy path contains a space" | set `RELAY_CACHE` to a path without spaces |
| repeated push rejection | check branch protection/permissions (`RELAY_RETRIES`) |
| rejected: secret shape | the text has a token/key/account-number shape; send a description without the value |
| name format error | `<capital letter (not T)>-<lowercase name>` |
| site address refused | only `https://<host>[:port]` or loopback `http://127.0.0.1` (tokens are never sent in plaintext) |

## Backup is failing
Look for `backup fail …` in `relay-backup` logs: deploy key permissions, `known_hosts`, write access to the backup repository, the `--work` folder state. A force-push, merge or deleted line found in the backup repository stops the backup (suspected tampering) — a human must look.
