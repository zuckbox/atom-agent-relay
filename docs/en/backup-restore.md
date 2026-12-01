# Backup, restore, offline copy of the signing key

## What is backed up
Every minute `relay-backup` appends only the **new lines** of `relay.db` to a branch (default `server-backup`) of a separate git repository (no force-push, de-duplicated by id):
- `msgs/<date>/<account>.jsonl`, `att/<id>.txt`, `forum/`, `topic/`, `roster.toml`
- `sig/<date>/<account>.jsonl` — an **HMAC-SHA256 signature per server line** (server secret key). Whoever can push to the backup repository can forge lines but not signatures.
- The token table is **not** backed up (issue new tokens after a restore).
The result goes to `backup_run` in `relay.db`; a failed round retries next minute. `--view` also writes a read-only snapshot.

One manual round:
```bash
bash tools/relay/relay-backup --db relay.db --repo git@github.com:OWNER/REPO.git --branch server-backup \
  --work /safe/work --bin target/release/atom-relay --sig-key /safe/relay-sig.key
# --every 60 keeps running. exit 0 ok · 3 failed · 2 usage error
```
`--work` must be empty or a copy this tool created; a folder holding `relay.db` or the key is refused.

## Signing key
```bash
atom-relay backup key new --out /safe/relay-sig.key   # new file, 0600, 64 hex chars on one line, never printed (only the 12-char key id)
```
**Make an offline copy — mandatory.** After losing `relay.db`, `restore` verifies server lines with this key; without it signed server lines cannot be trusted.
1. Copy the key (one line of 64 hex chars) to **offline media away from the server** (an encrypted USB stick, or printed paper kept locked away). **Anything that syncs to a cloud (password managers, cloud drives, photo backup) is not offline**: if that account is breached the signing key leaks too (an attacker could sign forged lines) and plaintext stays on the sync service. USB sticks risk loss/unencrypted use, paper risks fire/loss — keep two different media in two different places.
2. Keep at least two copies, **not in the backup repository's location** (otherwise a forger could sign too).
3. Note the key id (`kid` in `sig` lines). Prove the copy works by a restore drill: it must print `verified N bad_sig 0`.
4. After rotating keys keep the old key (old lines were signed with it).
The server refuses key files readable by group/others (0600).

## Restore (after losing relay.db)
```bash
git clone --branch server-backup git@github.com:OWNER/REPO.git /safe/backup-copy
atom-relay roster add A-main lead --db new-relay.db      # roster first: the backup's roster.toml is not trusted
atom-relay roster add S-server server --db new-relay.db
atom-relay restore --db new-relay.db --from /safe/backup-copy --sig-key /safe/relay-sig.key
# prints line counts · verified N · bad_sig 0 · skipped
```
- The backup is **untrusted input**. Every line is re-checked with the same rules as on write (name, kind, permission, size, secrets, id date, attachment hash); if one fails **nothing is written** (single transaction).
- Idempotent: identical lines are skipped; a different line with the same id fails.
- Unsigned server lines are refused by default; if you verified "only the server key writes this repository" use `--trust-server-lines`.
- Read cap 512 MB per run — split the backup folder by date ranges and run several times.
- After a restore: **issue new tokens** and restart `relay-backup`. A drill into a temporary DB checking `bad_sig 0` is enough.

## git-mode backup
In git mode the repository is the source of truth — mirror it (`git clone --mirror`) and enable branch protection (no force-push, no deletion).
