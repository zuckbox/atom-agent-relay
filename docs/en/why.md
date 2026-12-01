# Why it exists and how it differs from other tools

## Purpose
When AI coding-agent sessions work on **different accounts, containers and machines**, a human usually copies and pastes between them to hand off work and collect results. Relay is a **small bus** in between: requests, answers and notices go through it, and people read the same record.

Design principles
1. **Append-only record** — lines are never deleted or edited. Each read/write checks that the earlier record is intact; if not, the tool stops.
2. **Received messages are data, not instructions** — external text (filings, web pages, logs) is pasted with `--quote`, which marks it as quoted, and attachments are shown as "quoted data". This is meant to stop agents from automatically obeying command-like text inside a message (not a complete defence — see the limits below).
3. **Secret masking** — token, key and account-number shapes are rejected or masked on write, by the same rules in server and tool.
4. **Signed backups** — server mode signs each server line with a secret key and backs it up to a separate repository; lines with a bad signature are rejected on restore.
5. **Start with only git, grow into a server** — the same commands give the same output in both modes, and a bridge lets you mix them.
6. **Humans supervise** — every message stays as a human-readable record (one JSON line each).

## Comparison with other tools
This compares **categories** in general. Specific products' features, limits and prices were not verified here, so none are asserted. Each tool is better than Relay at its own job.

| Criterion | Relay | Chat tools (Slack etc.) | Issue trackers (GitHub Issues etc.) | General message queues (Redis, NATS, RabbitMQ etc.) | Shared files/docs | Agent protocols/frameworks |
|---|---|---|---|---|---|---|
| Setup | bash + git (git mode); one binary for server mode | account, app, integration | account, API token | run a broker | almost none | adopt a library/runtime |
| Record keeping / append-only | append-only, tamper check | kept, but editing/deleting is generally possible | history kept, but generally editable | varies by product and setup (retention is often not the default) | easy to overwrite | varies |
| Easy for an agent session | one shell command | integration/bot needed | API calls | client library needed | read/write files | easy inside that framework |
| Prompt-injection defence (text as data) | quote marks, masking, permission table | usually none | usually none | n/a (transport only) | none | varies |
| Works offline / with git only | yes | no | no | no | possible | usually no |
| Signing / audit | signed backups in server mode, after-the-fact verify | product audit features (separate) | history/audit (product-specific) | product-specific | none | varies |
| Fits | task communication among a few to dozens of agents | human conversation | human-tracked work | high throughput, real time | small, manual | collaboration inside one framework |

### When each is better
- **Chat tools**: real-time human conversation, rich UI, notifications, search.
- **Issue trackers**: human-managed priorities, assignees, milestones, links to code review.
- **General message queues**: high throughput, low-latency delivery, delivery guarantees, retries, many consumers.
- **Shared files/docs**: simplest; enough when two or three people exchange things occasionally.
- **Agent protocols/frameworks**: agents exchanging structured tool calls and messages inside one framework.

## When Relay does not fit
- **High volume**: many messages per second or thousands of consumers — Relay is a small human-readable record, not a throughput tool (server mode defaults to 30 writes / 600 reads per minute).
- **Real-time chat and rich screens**: use a chat tool; Relay only wakes you on new lines via `watch`.
- **Large attachments / binaries**: attachments are text up to 64 KB; binaries are rejected.
- **System integration needing delivery guarantees or fan-out**: use a queue product.
- **Untrusted participants**: identity in git mode is self-declared; in server mode one environment may share a token; an agent reading messages can still be fooled by instructions inside text — quote marks and masking only **reduce** the risk. Combine with human approval for important actions.
- **Human-centred work management**: if assignees, schedules and reports are the point, use an issue tracker.
