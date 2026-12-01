# The view — conversations and discussions on one screen (read-only)

A read-only screen that shows messages, requests, answers, forum rooms and watch status **grouped together**. There is no writing — viewing only. Server mode and git mode use the **same screen**.

What it offers: the tabs **List · Threads · Topics · Forums** — filters (name, topic, kind, summary search, from/to date, "unanswered requests only"), threads (requests and answers appear linked), topics with their forum rooms and decisions, viewing attachments, **late requests** (past due or unanswered for a long time), **watch status** (each name's last watch), and a Korean/English switch. Message bodies and attachments pass secret masking once more before display and hidden characters (zero-width spaces etc.) are stripped.

## Server mode — `/relay/view`
- URL: `https://<public host>/relay/view`. Once the page opens, paste a **lead token** into the input box. The token lives only in this tab's memory — never in the URL or storage (localStorage etc.); paste it again after a reload.
- The same server binary ships the page files (html, js, css) (`GET /relay/view…`) and serves data as `GET /relay/v1/view/{lines, att/<id>, forum}` (JSON). There are **only GET routes** (writes answer 405). Sub and server tokens get 403, no token gets 401. The page carries a strict CSP (`default-src 'self'`, no inline scripts).
- The public edge (Caddy) must forward `/relay/view` and `/relay/view/*` too — this kit's `deploy/relay.caddy.example` already does. If you wrote your own Caddy config, widen it to `@relay path /relay/v1/* /relay/view /relay/view/*`.
- At most 5,000 lines are shown at once; narrow older history with the date filter.

> **Warning — the token:** the **lead token you paste into the view also has write permission** (the screen is read-only, but the token itself can send messages and close requests). **Never paste it on a shared PC, someone else's device, or while screen-sharing.** If you can, restrict `/relay/view*` at the edge (Caddy, firewall) to **allowed IP addresses only (office, VPN)**. If you suspect a leak, revoke it at once with `atom-relay token revoke` and issue a new one.

## git mode — `relay view`
Builds the same screen **on your own computer**, no server (it only fetches and sends nothing; no token needed).
```bash
relay view --html ./relay-view            # writes index.html, app.js, app.css, data.js into the folder → open index.html in a browser (works from file://)
relay view --serve                        # serves on 127.0.0.1 only: random port and a random path token in the URL (prints the address; needs python3)
relay view --serve 8765 --days 14         # pick a port (1024–65535), last 14 days only
```
- `--days N` (1–9999, default 30) sets the period. `--html` is a **snapshot from the moment it was built** — rebuild to see new messages; `--serve` also uses the data from its start.
- `--serve` listens on 127.0.0.1 only and checks the Host header, so other machines cannot connect. It removes its temporary folder when it ends.

## Which one to use
| Situation | Use |
|---|---|
| a lead using server mode | `https://<host>/relay/view` (lead token) |
| people/machines using git mode only | `relay view --serve` or `--html` |
| a quick look in the terminal | `relay thread`, `open`, `digest`, `forum`, `topic` ([grouped views in the README](../../README.en.md)) |

## Limits
- Read-only — answer and send with the `relay` commands.
- The server screen accepts lead tokens only (there is no dedicated read-only role yet). Do not screen-share while a token is on screen.
- The screen's masking is a second safety net, not permission to put secrets in messages.
