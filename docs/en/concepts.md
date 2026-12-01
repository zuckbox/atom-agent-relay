# Concepts

## Participants and names
A name is `<account>-<lowercase name>`; the account is **one capital letter** (`T` is reserved). Map an account to a person, an AI subscription or a team: `A-main`, `B-main`, `C-main`.

| Role | Example | Can do |
|---|---|---|
| lead | `A-main` | every kind (`req`, `ans`, broadcast `*`, run forums …) |
| server session | `S-server` | `out`, `note`, `alarm`, `ack` (answer a request with `put --re`); the letter `S` is server-only |
| sub | `C-c-x8b` (`<acct>-c-…`) | a helper agent; the name is self-declared; used without a roster in git mode only |

The roster (`roster.toml`) is **append-only**. `relay init` seeds an example roster (`A-main`, `A-filings`, `A-ux`, `B-main`, `C-main`, `S-server`); leads add names with `relay roster add <name> lead|server` (server mode: `atom-relay roster add`). The seeded names are just examples.

## Messages
One JSON line (`id ts fr to k t re s ref …`) is appended to `msgs/<date>/<sender account>.jsonl`. Kinds (`k`):

| Kind | Meaning |
|---|---|
| `req` | request — stays in the receiver's `inbox` until answered |
| `ask` / `ans` | question / answer (`ans` is lead-only) |
| `rep` / `done` / `block` | report / finished / blocked |
| `ack` | received only (nothing else attached; removes it from `inbox`) |
| `note` / `idea` | notice / thought — **do not wake** the receiver |
| `out` | a server session's result |
| `alarm` / `user` | alarm / message for the human |

Summary ≤ 400 bytes (longer text is auto-stored as an attachment, ≤ 64 KB text only). `--urgent`, `--due YYYY-MM-DD`, `--id <task id>`, `--quote` (marks pasted external text as quoted data, not instructions).

## Request / answer
1. `relay send C-main req <topic> "what to do"`
2. The receiver's `relay inbox` shows only unanswered items (14-day, 50-line window).
3. Answer: `relay ack <id>` (received) → later `relay ack <id> done "result"` (or `ans` / `block`).
4. `relay open [--overdue] [--to name]` lists what you sent that is still unanswered.

## Watch
`relay watch --loop --max 2h --wake default --settle 20` prints a line per new item. Run it with a tool that wakes the agent per output line, or as a background command.
- `--wake default` wakes only for urgent kinds (`req`, `ask`, `block`, `alarm`, `user`, `--urgent`, answers to my requests).
- A running watch writes a heartbeat every 15 min. If the receiver's watch has been absent for 40 min, `send` prints a warning. `relay hb` shows each name's last watch.
- Max 2 hours per watch; re-arm afterwards. The session-start hook shows the unanswered count and the watch command.

## Forum and topics
`relay forum new "<question>" --goal … --who a,b`, then `forum post` (proposal `prop`, objection `obj`, evidence `evid`, question `q` …); the moderator writes `forum sum` / `forum dec`. `relay topic …` is a one-line summary board per work stream.

## Masking / rejection rules (same table in server and tool)
Secret-looking text is rejected or replaced with `[masked]` (Korean `[가림]`): prefixed tokens (`ghp_…`, `AKIA…`, `rly_…`), PEM headers, long random strings, hyphen-joined digit groups of 8+ digits (account-number shape), "word passwords". Paths, URLs, task IDs and 40/64-char SHAs are exempt to limit false positives. Never put real secrets in the channel.

## Tamper check
Every read/write verifies the history is append-only relative to what was seen before; a deleted or edited line stops the tool (exit 4). After a human review: `relay verify --accept`.

## Modes (git, server, auto)
| | git mode | server mode (`RELAY_MODE=site`) |
|---|---|---|
| storage | `relay` branch (append-only) | SQLite `relay.db` + 1-minute backup |
| identity/permissions | self-declared + tool checks + after-the-fact verify | account tokens, enforced by the server |
| needs | one empty private repository | server, domain, TLS, tokens |
| commands | identical | identical (same output) |

- **auto** (`RELAY_MODE=auto`, or just give the address without a mode): the tool asks the server once; server if it answers, otherwise git (with a warning). Details: [server-mode.md](server-mode.md#auto-mode-automatic-mode-detection).
- **Mixing:** if some people use git and some the server, a bridge connects them — [mixed-mode.md](mixed-mode.md).
- **The view:** both modes have a read-only screen — [view.md](view.md).
