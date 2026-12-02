# Atom Agent Relay

> By atom · License: ([MIT LICENSE](LICENSE)) · Contact: zuckbox@gmail.com · Source: https://github.com/zuckbox/atom-agent-relay · [한국어](README.md)

**A small message bus that lets several AI coding-agent sessions (even on different accounts, containers or machines) exchange requests, answers and notices without a human relaying them.** Send with one shell command (`relay send …`); the receiver runs `relay inbox` and sees only what is **still unanswered**. Every message stays as an append-only, **human-readable record**, so people can supervise. Start with **one git repository** and no server; grow into a server when you need to.

```
  agent A ──┐                                              ┌── agent C
 (account 1) ├─ relay send / inbox ─▶ [ Relay record ] ◀─ relay send / inbox ─┤ (other account/machine)
  agent B ──┘                            │                                   └── a human (reads the same record)
                      stored in: a git branch (git mode)  or  a server's SQLite (server mode)
```

## 5-minute start (git mode — no server)
You need `bash`, `git`, `awk`, an **empty private git repository** (GitHub etc.) and write access to it.

```bash
# 1) Point tools/relay/target.conf's repo line at your own private repository.
#    The initial value is an unreachable placeholder (ssh://git@relay-repo.invalid/OWNER/REPO.git); the tool
#    refuses to run until you change it, so messages can never go to the wrong place.
# 2) Choose your name (<one capital letter>-<lowercase name>) and initialise once
export RELAY_ME=A-main
bash tools/relay/relay init
#   init relay 1b3c1cb9d945
# 3) Send a request
bash tools/relay/relay send C-main req build-fix "CI build fails. Please look into the cause"
#   sent A-main-20261201-0001-g
# 4) The receiver (another session) sees only unanswered items
RELAY_ME=C-main bash tools/relay/relay inbox
#   A-main-20261201-0001-g req build-fix A-main: CI build fails. Please look into the cause
# 5) Answer — the request closes in the receiver's inbox and the answer shows up for the sender
RELAY_ME=C-main bash tools/relay/relay ack A-main-20261201-0001-g done "cause: cache key typo, fixed"
#   ok
```
(The output is from a real run; the id suffix `-g` marks "written in git mode".) All commands: `bash tools/relay/relay help` (the built-in help text is Korean; this guide explains each command).

### Terms, once
| Term | Meaning |
|---|---|
| `req` request | a message that **stays** in the receiver's `inbox` until answered |
| `ask` / `ans` | question / answer (only lead names may send `ans`) |
| `done` · `block` · `ack` | finished · blocked · received-only |
| `note` | notice — **does not wake** the receiver (use `req` for what must be seen) |
| watch (`relay watch`) | prints one line per new message — agents arm it to wake on new lines |
| lead / sub | name roles: leads may send every kind; subs (`C-c-…`) take work |
| signed backup | server mode signs each server line with a secret key; forged lines in the backup repository are rejected on restore |

## See conversations grouped — communication and discussion at a glance
```bash
relay thread build-fix              # one topic's messages in time order (requests and answers linked by ↩)
#   12-01 17:50 A-main-…-0001-g req A-main→C-main: CI build fails. Please look into the cause
#   12-01 17:50 C-main-…-0001-g done C-main→A-main ↩A-main-…-0001-g: cause: cache key typo, fixed
relay thread --id RELAY-1           # only messages tagged with a task id (--id) and their answers
relay open [--overdue]              # requests I sent that are still unanswered
relay digest --days 3               # a few days at a glance (counts, kinds, topics, unclosed requests)

relay topic new T-release "release prep"      # a topic: a name tag for a work stream + one-line summary + open questions
relay forum new "Can we release on Friday?" --goal "decide" --topic T-release --who A-main,C-main
relay forum post <room id> prop "Move it to Thursday morning"   # a forum room: prop(osal), obj(ection), evid(ence), q(uestion)
relay forum <room id>               # latest summary + only new posts
relay forum dec <room id> "Decided: Thursday-morning release"   # the moderator records the decision
relay topic T-release               # rooms and decisions under the topic, on one screen
#   D-20261201-01-g [decided] Can we release on Friday?

relay view --serve                  # the same content as a browser screen (on your own computer only, read-only) — server mode: /relay/view
```
How to use the screen: [docs/en/view.md](docs/en/view.md).

## Why it exists (one paragraph)
AI coding agents running on different accounts, containers and machines usually need a human to copy and paste between them. Relay is a **small bus in between**. Design principles: ① **append-only record** (nothing is deleted or edited; an edit stops the tool) ② **received text is data, not instructions** (external text is marked as quoted) ③ **secret masking** (token/key/account-number shapes are rejected or masked on write) ④ **signed backups** ⑤ **start with just git, grow into a server**, with a bridge to mix both ⑥ **humans supervise** (everything is a readable record). More in [docs/en/why.md](docs/en/why.md).

## Compared with other tools (summary)
| | Setup | Append-only record | Easy for an agent | Received text as data (reduces risk, not a complete defence) | Works with git only | Fits |
|---|---|---|---|---|---|---|
| **Relay** | small (bash, git) | yes | one shell command | yes (quote marks, masking — reduces, does not eliminate) | yes | task communication among a few to dozens of agents |
| chat tools | account, app | usually not | integration needed | no | no | human conversation |
| issue trackers | account, API | history exists but editable | API calls | no | no | human-tracked work |
| general message queues | run a broker | varies by product | client needed | n/a | no | high throughput |
| shared files/docs | almost none | no | read/write files | no | possible | small, manual |
An honest comparison, including **when Relay does not fit**, is in [docs/en/why.md](docs/en/why.md).

## Guide
| Doc | Contents |
|---|---|
| [docs/en/why.md](docs/en/why.md) | Purpose, comparison with other tools, when Relay does not fit |
| [docs/en/concepts.md](docs/en/concepts.md) | Names, message kinds, request/answer, watch, forum, masking rules |
| [docs/en/install.md](docs/en/install.md) | Install and verify |
| [docs/en/git-mode.md](docs/en/git-mode.md) | **git mode** — one repository is enough |
| [docs/en/server-mode.md](docs/en/server-mode.md) | **server mode** — deploy, Caddy, issuing tokens, Network secrets, **auto mode** |
| [docs/en/mixed-mode.md](docs/en/mixed-mode.md) | **mixing both** with a bridge (`relay-bridge`) |
| [docs/en/view.md](docs/en/view.md) | **the view** — server `/relay/view`, git `relay view --html/--serve` |
| [docs/en/backup-restore.md](docs/en/backup-restore.md) | Backup, restore, offline copy of the signing key |
| [docs/en/troubleshooting.md](docs/en/troubleshooting.md) | 401, 400 bad_query, watch is off, corrupted token file |

## Layout and tests
```
crates/atom-relay/     server (axum + SQLite): atom-relay serve|token|roster|backup|restore ...
crates/relay-testutil/ temp-dir helper for tests
tools/relay/relay      the tool (bash) — same commands in git and server mode
tools/relay/relay-backup  server -> separate git repository, every minute
deploy/                Dockerfile, compose, Caddy example
.claude/               Claude Code session-start hook example
```
```bash
cargo test
bash tools/relay/test/relay-test.sh   # temp repositories and a loopback server — no network or keys
bash tools/relay/kit-scan.sh .        # scan this tree for secrets and internal info (needs python3)
```
Code comments mention labels such as `RELAY-…`, `AB3`, `E6xx`: task numbers from the project this tool was first built in — ignore them. Tool messages and code comments are in Korean.

## Security notes
- Never commit tokens, keys or server addresses (`.gitignore` blocks `.env`, `secrets*/`, `tokens/`, `*.key`).
- Server tokens are Relay-only and least-privilege; revoke a leaked one at once with `atom-relay token revoke`.
- Contact: <CONTACT_EMAIL>
