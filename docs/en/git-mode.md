# git mode — one repository is enough

Messages live on the `relay` branch of one **empty private repository** as append-only commits.

## 1. Pick the target
`tools/relay/target.conf` (env `RELAY_REPO` / `RELAY_BRANCH` win):
```
repo = git@github.com:OWNER/REPO.git     # origin | origin-relay | URL/path
branch = relay
```
`origin` = this working repository's origin; `origin-relay` = origin URL + `-relay`. A **separate private repository** is recommended so write access is limited to the channel. Everyone needs write access (deploy key/token). Branch protection (no force-push/deletion) makes append-only complete.

## 2. Start
```bash
export RELAY_ME=A-main
bash tools/relay/relay init       # once: first commit (roster.toml, README.md)
bash tools/relay/relay roster
bash tools/relay/relay roster add D-main lead     # leads only
```
The tool keeps a working copy in `RELAY_CACHE` (default `.git/relay-cache`); the path must not contain spaces.

## 3. Daily commands
```bash
relay send C-main req task-7 "find the build failure" --urgent
relay inbox
relay watch --loop --max 2h --wake default --settle 20
relay ack <id> done "cause: …"
relay show <id> ; relay thread task-7 ; relay open ; relay digest --days 3
relay put report.txt --t task-7 --to A-main --s "conclusion" --re <request id>
```
A rejected push is retried after fetching (`RELAY_RETRIES`, default 8). Never force-pushes.

## 4. Limits (what server mode adds)
Identity is self-declared; permissions and masking are checked by the **tool**. Someone writing directly to the repository bypasses the tool but `relay verify` catches it afterwards. If the server must enforce identity and permissions, use [server mode](server-mode.md).
