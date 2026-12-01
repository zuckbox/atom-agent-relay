# Mixing git mode and server mode with a bridge

Use this when part of the team runs git mode (one repository) and part runs server mode (tokens) and you want **both sides to see each other's messages** — during a migration, or when some participants cannot use the server. The bridge tool is `tools/relay/relay-bridge`.

## At a glance
```
 server-mode names (A, B)         bridge (relay-bridge, every minute)        git-mode names (C, D)
 ┌───────────────┐   (2) every server line, original id and bytes   ┌─────────────────────────┐
 │ relay.db       │ ────────────────────────────────────────────▶ │ git repository, relay    │
 │ (server)       │ ◀──────────────────────────────────────────── │ branch (what C, D use)   │
 └───────────────┘   (1) only git lines (-g), checked, into server    └─────────────────────────┘
```
- **Each name lives in one mode.** E.g. `A-*`, `B-*` use the server; `C-*`, `D-*` use git. Add the git participants to the **server roster** too (`atom-relay roster add C-main lead --db …`).
- **git → server (1):** only lines written in git mode (id ends in `-g`) enter the server through `atom-relay restore`. Roster, permissions, size, secrets and format are re-checked per line (idempotent — identical lines are skipped); a bad line is **quarantined alone** (so is the chain of replies to it); the rest keep flowing.
- **server → git (2):** **every** server line (id without `-g`) is appended to the git repository with its original id and bytes. Git holds the complete record, so you can keep working in git if the server stops. A given id enters only once.
- **No loops:** (2) never sends `-g` lines and (1) never newly admits server lines (if the server already has the same line it counts as `same`).
- **No impersonation:** (1) reads only the files of the **git-mode accounts** you list with `--accept-accts`. A file written under a server-mode account (`A`, `B`, `S`) on the git side is rejected with an alarm. Identity on the git side is self-declared; the bridge never gives a git name server privileges — the server re-judges every line.
- **Alarms:** quarantine, impersonation, forged server lines, pre-empted ids and repeated failures are written to the server DB as `alarm` lines from the server session (`S-server`), so they reach the leads' inboxes.

## Setup (server side, Docker compose)
The bridge runs **separately** from the backup (different target branch, working copy and checkpoint, so one's failure never spreads; and you can stop/start it on its own).
1. Create a **new deploy key with write access to the git-mode repository** (the private repository holding the `relay` branch C and D use) — a key **different from the backup key** is recommended. Put it at `deploy/secrets-relay/relay_bridge_key` (owned by uid 10001, mode 0600) next to a `known_hosts` whose fingerprints a human compared.
2. Edit `.env`:
```
RELAY_BRIDGE_REPO=git@github.com:OWNER/REPO.git   # the git-mode repository (not the backup repository)
RELAY_BRIDGE_BRANCH=relay                          # the branch git mode uses (same as target.conf branch)
RELAY_GIT_ACCTS=CD                                 # letters of git-mode accounts — never server-mode accounts (A, B, S)
```
3. Start it: `docker compose -f deploy/docker-compose.yml --env-file .env --profile bridge up -d relay-bridge` (profile `bridge` — off by default). With empty values the bridge refuses to start (the safe side).
4. Check: `docker compose … logs --tail 20 relay-bridge` shows `bridge ok upto N to_git X from_git Y` (X lines server→git, Y lines git→server; `bridge fail …` means a failed round that is retried next round); a server-side message must show up in git-side `relay inbox` exactly once and vice versa.

One manual round:
```bash
bash tools/relay/relay-bridge --db relay.db --repo git@github.com:OWNER/REPO.git --branch relay \
  --accept-accts CD --work /safe/bridge-work --bin target/release/atom-relay
# --every 60 keeps running. exit 0 ok · 3 failed · 2 usage error. --help for the full description
```
A round = fetch (detect force-push, merges, deleted lines) → (1) restore → (2) export → append-only self-check → commit → non-forced push (on rejection fetch and start over, `--retries` times). It does not use the signing key (server-line signing belongs to the backup branch).

## For the people using it
Git-mode participants change nothing — `relay send/inbox` as usual; so do server-mode participants. To let the **tool pick the mode itself** in a mixed environment, use [auto mode](server-mode.md#auto-mode-automatic-mode-detection).

## Turning it off / back
- Stopping the bridge (`docker compose … stop relay-bridge`) makes the sides independent again; accumulated lines stay.
- Moving a server-mode participant back to git mode: announce, block writes, confirm the last backup, set `RELAY_MODE=git`. Coming back to the server later: `restore` the git lines made in between (idempotent).
- To re-read quarantined lines delete `.git/relay-bridge-restored` in the bridge working copy (the next round re-reads everything). If it stopped on a force-push/merge detection, delete `.git/relay-bridge-last` after a human has looked.

## Limits and cautions
- A round reads within 8 MB per file and 64 MB total (protects container memory). Big files and bad lines are quarantined.
- Server secrets (signing key, token table) are invisible to the bridge: the service mounts only the deploy key and `known_hosts`.
- Enable branch protection (no force-push/deletion) on the git-mode repository to make append-only complete.

## Checklist
- Does the same message appear **exactly once** on each side (`relay show <id>`)? Do answers (`ack`/`ans`) close the request in both inboxes?
- Are lines with a bad signature, names outside the roster, and git files under server-mode account names rejected/quarantined (does an `alarm` line appear)?
- Does stopping and starting the bridge create no duplicates (idempotent)?
