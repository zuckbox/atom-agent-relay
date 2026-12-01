# Server mode — deploy, Caddy, tokens, Network secrets

`atom-relay` (axum + one SQLite file) is the source of truth; the tool speaks the same commands to `https://<host>/relay/v1/*`. Tokens decide account and role, so identity, permissions and masking are **enforced by the server**.

```
 client (relay tool) --TLS--> edge (Caddy) --internal net--> relay (atom-relay) --> relay.db
                                                              └ relay-backup (1 min) --SSH--> separate private git repo
```
Services in `deploy/docker-compose.yml` (plus the optional `relay-bridge` — [mixing modes](mixed-mode.md)): `relay` (inbound only, no host port), `relay-backup` (outbound only), `edge` (Caddy; only `/relay/v1/*` is forwarded, everything else 404).

## 0. You need
A server with Docker/compose, a domain + DNS A record, a **separate private git repository** for backups, and an SSH deploy key that writes to that repository only.

## 1. Settings
```bash
cp .env.example .env && chmod 600 .env
# RELAY_HOST=relay.example.com
# RELAY_BACKUP_REPO=git@github.com:OWNER/REPO.git
# RELAY_BACKUP_BRANCH=server-backup
```
`.env` and `deploy/secrets-relay/` are never committed (`.gitignore`).

## 2. Backup secrets (server only, owned by uid 10001, mode 0600)
```bash
install -d -o 10001 -g 10001 -m 0700 deploy/secrets-relay
# 1) deploy key: SSH key for the backup repository only -> deploy/secrets-relay/relay_deploy_key
# 2) known_hosts: ssh-keyscan -t ed25519 github.com > deploy/secrets-relay/known_hosts
#    compare `ssh-keygen -lf …/known_hosts` with the fingerprint published by GitHub (a human step; stop if different)
# 3) signing key: step 3 below
```
`relay-backup` refuses to start without a signing key (it never makes unsigned backups).

## 3. Image, keys, roster, tokens
```bash
R='docker compose -f deploy/docker-compose.yml --env-file .env run --rm --no-deps'
docker compose -f deploy/docker-compose.yml --env-file .env build

# signing key (new file, 0600, never printed; keep an offline copy: backup-restore.md)
$R -v "$PWD/deploy/secrets-relay:/k" relay backup key new --out /k/relay-sig.key

# roster first — use your own names
$R relay roster add A-main lead --db /data/relay/relay.db
$R relay roster add S-server server --db /data/relay/relay.db

# issue a token — the plaintext goes only to the --out file (new, 0600); move it away at once
# keep the token folder OUTSIDE the repository so it can never be committed
install -d -o 10001 -g 10001 -m 0700 "$HOME/relay-tokens"
$R -v "$HOME/relay-tokens:/out" relay token new --db /data/relay/relay.db --account A --role lead --label a-main --out /out/a-lead
$R relay token list --db /data/relay/relay.db       # id (12 chars), account, role, label — never the value
$R relay token revoke <12-char id> --db /data/relay/relay.db
```
Token roles: `lead`, `sub`, `server`. If the token's account/role differs from the name's, the server answers `role_mismatch`.

## 4. Start and Caddy
```bash
docker compose -f deploy/docker-compose.yml --env-file .env up -d
docker compose -f deploy/docker-compose.yml ps
docker compose -f deploy/docker-compose.yml logs --tail 20 relay-backup    # "backup ok upto N"
```
`edge` uses `deploy/relay.caddy.example` as its Caddyfile: it forwards only `/relay/v1/*` and the view screen `/relay/view*` of `RELAY_HOST` to `relay:8791`, 404 otherwise, automatic TLS, 320 KB body cap, no response timeout (long-poll `/relay/v1/wait` ≤ 50 s). If you already run Caddy, take just the site block (it must forward the view screen `/relay/view*` too — [view.md](view.md)); after edits run `caddy validate` then `caddy reload`.

Check (401 without a token is the healthy answer):
```bash
curl -s -o /dev/null -w '%{http_code}\n' "https://relay.example.com/relay/v1/inbox?me=A-main"   # 401
```
Rate limits (30 writes / 600 reads per minute) and the 256 KiB body cap are server defaults (`serve --rate-write --rate-read`).

## 5. Client setup
```bash
export RELAY_MODE=site RELAY_URL=https://relay.example.com RELAY_ME=A-main
```
| Environment | Token | How |
|---|---|---|
| cloud agent session (Claude Code cloud, …) | **Network secrets** | below |
| server / personal PC | file | `export RELAY_TOKEN_FILE=/safe/path/a-lead` (0600, one line) |
| local tests | variable | `RELAY_TOKEN=…` (lands in shell history — tests only) |

### Network secrets (no plaintext token in the cloud environment)
Environment variables are visible in the settings page, so do not put the token there. In the cloud environment's **Network secrets** (a per-host secret header store) register:
1. host = your relay host (`relay.example.com`)
2. header `Authorization` = `Bearer <the whole issued token (rly_…)>`
3. It applies from the **next new session**.

If neither `RELAY_TOKEN` nor `RELAY_TOKEN_FILE` is set, the tool sends a placeholder (`rly_proxy-fills-this`, not a secret) and the proxy overwrites `Authorization` for that host with the real token. If nothing overwrites it the server returns 401 and the tool explains "the network secret did not reach this host". A variable set to an **empty value** stops the tool (it must not silently climb to another privilege).

Network secrets hold one value per host, so every session in that environment shares one account/role. Sub agents therefore do not use server mode — they message their lead (the tool refuses server mode for sub names `…-c-…`; do not borrow a lead name).

## auto mode (automatic mode detection)
In an environment that mixes git and server mode (some accounts have a token, some do not) the **tool asks the server once and picks the mode.** It works the same wherever the token comes from (proxy, file, variable).
```bash
export RELAY_URL=https://relay.example.com RELAY_ME=A-main   # giving only the address, without a mode, means auto
# or explicitly: export RELAY_MODE=auto      (an explicit git or site is used as is, no detection)
relay mode                                                   # prints just the mode in effect
```
- **Detection:** one `GET /relay/v1/hb` to the server with a short timeout (`RELAY_AUTO_TIMEOUT`, default 3 s). A 2xx means **server**.
- **Unreachable or refused (401, 403, connection failure, bad address/token setup) means git**, with a warning that states the reason (git is the normal path for an account without a token).
- **A transient failure (429, 5xx, other HTTP) does not fall back to git — it stops** (exit 3), so lines do not split from server-mode users. Retry shortly, or use `RELAY_MODE=git` if you only want git.
- **An address where the server has ever worked never falls back to git** (history, sticky). A later 401 gives exit 2 with a token hint, anything else exit 3. To clear the history delete the `auto.state` file named in the message.
- **Sub names (`…-c-…`) do not ask the server and use git** (server mode is for leads).
- **No silent switch:** stderr shows `mode: server (auto)` or `mode: git (auto — reason)` plus a warning, and human-oriented commands also print one line to stdout (machine-read outputs — `mode`, `watch`, `hb`, `inbox --count`, `--new` — do not).
- **Cache:** the result is stored with a timestamp in the state folder `site-<address checksum>/auto.state` (no token, 0600). Lifetimes: server `RELAY_AUTO_TTL` (600 s), a failure that went to git `RELAY_AUTO_FAIL_TTL` (60 s), a 401 `RELAY_AUTO_AUTH_TTL` (600 s). A changed token source or a 401 on a server command triggers a new detection. A `watch` that started in git asks again every `RELAY_AUTO_REPROBE` (120 s) and, when the server comes up, announces it and restarts in server mode.
- `relay help` never detects, and without `RELAY_ME` it stops before detecting.

## 6. Security checklist
- [ ] Only 80/443 (edge) open; `relay` has no host port.
- [ ] `relay-data` is mounted only by relay and relay-backup (it holds token hashes).
- [ ] Token file 0600; move it away after issuing and delete the server copy in `$HOME/relay-tokens`.
- [ ] Deploy key writes to the backup repository only; host key checked by a human (`StrictHostKeyChecking=yes`).
- [ ] Signing key lives **outside** `relay.db` and the backup repository, with an **offline copy** ([backup-restore.md](backup-restore.md)).
- [ ] `kit-scan.sh` is clean.
