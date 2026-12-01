//! `atom-relay` — Relay 서버 실행 파일(설계(docs/concepts.md) AB3a). 배포(compose·Caddy·키)는 AB5(사람).
//!
//! ```text
//! atom-relay serve --db relay.db [--listen 127.0.0.1:8791] [--addr-file 파일] [--rate-write 30] [--rate-read 600]
//! atom-relay token new --db relay.db --account <A~Z, T 제외> --role lead|sub|server --label 이름표 --out 파일
//! atom-relay token list|revoke <id 12자> --db relay.db
//! atom-relay roster add <이름> lead|server --db relay.db · atom-relay roster list --db relay.db
//! atom-relay backup export --db relay.db --dir <백업 사본> [--sig-key 키 파일] · backup mark ok <upto>|fail <사유> --db relay.db · backup status --db relay.db
//! atom-relay backup key new --out 키 파일   (백업 서버 줄 서명 키 — 새 파일·0600, relay.db·백업 사본 밖에 둔다, RELAY-BK-SIG)
//! atom-relay restore --db relay.db --from <백업 사본> [--sig-key 키 파일] [--trust-server-lines]
//! atom-relay export-forum --db relay.db --out 폴더   (토론방·주제 백업 꼴 — relay 브랜치 forum/·topic/, AB3b)
//! ```
//! 백업의 git 받기·커밋·push는 `tools/relay/relay-backup`이 한다(이 실행 파일은 프로세스를 띄우지 않는다).
//! 토큰 평문은 `--out` 파일(새로 만듦, 0600)에만 쓴다 — 화면·로그에 찍지 않는다.

use atom_relay::{router, AppState, Limits, RelayDb, RelayErr, RestoreOpts, Role, SigKey};
use std::path::PathBuf;
use std::sync::Arc;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn die(msg: &str) -> ! {
    eprintln!("atom-relay: {msg}");
    std::process::exit(2)
}

/// `--이름 값` 옵션과 위치 인자를 나눈다(모르는 옵션은 거부).
fn parse(
    args: &[String],
    known: &[&str],
) -> (Vec<String>, std::collections::HashMap<String, String>) {
    let mut pos = Vec::new();
    let mut opt = std::collections::HashMap::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if let Some(name) = a.strip_prefix("--") {
            if !known.contains(&name) {
                die(&format!(
                    "모르는 옵션: --{}",
                    name.chars().take(20).collect::<String>()
                ));
            }
            let Some(v) = args.get(i + 1) else {
                die(&format!("--{name}에 값이 없다"))
            };
            opt.insert(name.to_string(), v.clone());
            i += 2;
        } else {
            pos.push(a.clone());
            i += 1;
        }
    }
    (pos, opt)
}

fn open_db(opt: &std::collections::HashMap<String, String>) -> RelayDb {
    let Some(p) = opt.get("db") else {
        die("--db <relay.db 경로>가 필요하다")
    };
    // 처음 만들 때 0600(SQLite는 -wal·-shm을 본 파일과 같은 권한으로 만든다 — 검토 L6)
    if !std::path::Path::new(p).exists() {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        if o.open(p).is_err() {
            die("relay.db를 만들 수 없다");
        }
    }
    RelayDb::open(&PathBuf::from(p)).unwrap_or_else(|e: RelayErr| die(&e.msg))
}

fn write_token(path: &str, token: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(token.as_bytes())?;
    f.write_all(b"\n")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "serve" => serve(&args[1..]),
        "token" => token(&args[1..]),
        "roster" => roster(&args[1..]),
        "backup" => backup(&args[1..]),
        "bridge" => bridge(&args[1..]),
        "restore" => restore(&args[1..]),
        "snapshot" => snapshot_cmd(&args[1..]),
        "export-forum" => export_forum(&args[1..]),
        _ => {
            println!(
                "atom-relay serve --db relay.db [--listen 127.0.0.1:8791] [--addr-file 파일] [--rate-write 30] [--rate-read 600]\n\
                 atom-relay token new --db relay.db --account <A~Z, T 제외> --role lead|sub|server --label 이름표 --out 파일\n\
                 atom-relay token list --db relay.db · atom-relay token revoke <id 12자> --db relay.db\n\
                 atom-relay roster add <이름> lead|server --db relay.db · atom-relay roster list --db relay.db\n\
                 atom-relay backup export --db relay.db --dir <백업 사본> [--sig-key 키 파일] · atom-relay backup mark ok <upto>|fail <사유> --db relay.db · atom-relay backup status --db relay.db\n\
                 atom-relay backup key new --out 키 파일(서버 줄 서명 키 — relay.db·백업 사본 밖에)\n\
                 atom-relay restore --db relay.db --from <백업 사본> [--sig-key 키 파일 — 서명이 맞는 서버 줄을 받음] [--trust-server-lines — 서명 없는 서버 줄도, 백업 저장소가 서버 전용일 때만]\n\
                 atom-relay export-forum --db relay.db --out 폴더"
            );
        }
    }
}

/// 토론방·주제를 git 모드와 같은 배치(`forum/<D>/…`·`topic/<T>/…`)로 쓴다 — 백업 작업(AB3a-2)이 이 폴더를 커밋한다.
/// 내용은 추가 전용이라 다시 써도 앞 내용의 연장이다(meta는 같고 jsonl은 길어지기만).
fn export_forum(args: &[String]) {
    let (pos, opt) = parse(args, &["db", "out"]);
    if !pos.is_empty() {
        die("사용법: atom-relay export-forum --db relay.db --out 폴더");
    }
    let Some(out) = opt.get("out") else {
        die("--out <폴더>가 필요하다")
    };
    let db = open_db(&opt);
    let files = db
        .forum_files(atom_relay::View::Backup)
        .unwrap_or_else(|e| die(&e.msg));
    let root = PathBuf::from(out);
    let mut n = 0usize;
    for (p, b) in files {
        // 경로는 서버가 검사한 id로만 만들어진다 — 그래도 forum/·topic/ 밖·`..`는 쓰지 않는다
        if !(p.starts_with("forum/") || p.starts_with("topic/"))
            || p.split('/').any(|x| x.is_empty() || x == "..")
        {
            die("내보낼 경로가 이상하다");
        }
        let f = root.join(&p);
        // 출력 폴더 안의 심볼릭 링크는 따라가지 않는다(검토 L5) — 경로의 각 조각이 링크면 멈춤
        let mut cur = root.clone();
        for part in p.split('/') {
            cur.push(part);
            if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
                die("출력 폴더 안에 심볼릭 링크가 있다 — 쓰지 않는다");
            }
        }
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).unwrap_or_else(|_| die("폴더를 만들 수 없다"));
        }
        std::fs::write(&f, b).unwrap_or_else(|_| die("파일을 쓸 수 없다"));
        n += 1;
    }
    println!("ok 파일 {n}");
}

fn token(args: &[String]) {
    let (pos, opt) = parse(args, &["db", "account", "role", "label", "out"]);
    let db = open_db(&opt);
    match pos.first().map(String::as_str) {
        Some("new") if pos.len() == 1 => {
            let acct = opt
                .get("account")
                .and_then(|a| atom_relay::rules::acct_of_str(a));
            let Some(acct) = acct else {
                die("--account <대문자 한 글자, T 제외 — S는 서버>")
            };
            let Some(role) = opt.get("role").and_then(|r| Role::parse(r)) else {
                die("--role lead|sub|server")
            };
            let Some(label) = opt.get("label") else {
                die("--label <이름표>")
            };
            let Some(out) = opt.get("out") else {
                die("--out <파일> — 토큰은 화면에 찍지 않고 새 파일(0600)에만 쓴다")
            };
            if std::path::Path::new(out).exists() {
                die("--out 파일이 이미 있다(덮어쓰지 않는다)");
            }
            let (tok, short) = db
                .token_new(acct, role, label, now_ms())
                .unwrap_or_else(|e| die(&e.msg));
            if write_token(out, &tok).is_err() {
                // 쓰지 못한 토큰은 바로 폐기(평문이 어디에도 남지 않게)
                let _ = db.token_revoke(&short, now_ms());
                die("토큰 파일을 쓰지 못했다 — 만든 토큰은 폐기함");
            }
            println!("token {short} {acct} {} → {out}", role.as_str());
        }
        Some("list") if pos.len() == 1 => {
            for (s, a, r, l, c, rv) in db.token_list().unwrap_or_else(|e| die(&e.msg)) {
                println!(
                    "{s} {a} {r} {l} {c} {}",
                    rv.map(|v| format!("폐기 {v}"))
                        .unwrap_or_else(|| "살아 있음".into())
                );
            }
        }
        Some("revoke") if pos.len() == 2 => {
            db.token_revoke(&pos[1], now_ms())
                .unwrap_or_else(|e| die(&e.msg));
            println!("ok");
        }
        _ => die("사용법: atom-relay token new|list|revoke …(atom-relay help)"),
    }
}

fn roster(args: &[String]) {
    let (pos, opt) = parse(args, &["db"]);
    let db = open_db(&opt);
    match pos.first().map(String::as_str) {
        Some("add") if pos.len() == 3 => {
            let role = match pos[2].as_str() {
                "lead" => Role::Lead,
                "server" => Role::Server,
                _ => die("역할은 lead|server"),
            };
            db.roster_add(&pos[1], role, now_ms())
                .unwrap_or_else(|e| die(&e.msg));
            println!("ok");
        }
        Some("list") if pos.len() == 1 => {
            for (n, r) in db.roster_list().unwrap_or_else(|e| die(&e.msg)) {
                println!("{n} {r}");
            }
        }
        _ => die("사용법: atom-relay roster add <이름> lead|server | roster list"),
    }
}

/// 이미 있는 relay.db만 연다(백업·restore가 빈 DB를 새로 만들지 않게 — restore는 새 파일 허용).
fn open_existing(opt: &std::collections::HashMap<String, String>) -> RelayDb {
    let Some(p) = opt.get("db") else {
        die("--db <relay.db 경로>가 필요하다")
    };
    if !std::path::Path::new(p).exists() {
        die("relay.db가 없다");
    }
    open_db(opt)
}

/// 서명 키 읽기 — 키 파일이 `inside` 폴더(백업 사본) 안이면 거부(커밋에 섞이지 않게).
fn load_key(path: &str, inside: Option<&str>) -> SigKey {
    if let Some(dir) = inside {
        let k = std::fs::canonicalize(path).unwrap_or_else(|_| die("--sig-key 파일이 없다"));
        let d = std::fs::canonicalize(dir).unwrap_or_else(|_| die("폴더가 없다"));
        if k.starts_with(&d) {
            die("--sig-key가 백업 사본 안에 있다(커밋에 섞인다) — 밖에 둔다");
        }
    }
    SigKey::load(std::path::Path::new(path)).unwrap_or_else(|e| die(&e.msg))
}

fn backup(args: &[String]) {
    let (pos, opt) = parse(args, &["db", "dir", "sig-key", "out"]);
    match pos.first().map(String::as_str) {
        Some("export") if pos.len() == 1 => {
            let db = open_existing(&opt);
            let Some(dir) = opt.get("dir") else {
                die("--dir <백업 사본 폴더>")
            };
            let key = opt.get("sig-key").map(|k| load_key(k, Some(dir)));
            let r = db
                .backup_export_signed(std::path::Path::new(dir), key.as_ref())
                .unwrap_or_else(|e| die(&format!("{} ({})", e.msg, e.code)));
            println!(
                "upto {} lines {} atts {} skipped {} sigs {}",
                r.upto, r.lines, r.atts, r.skipped, r.sigs
            );
        }
        Some("key") if pos.len() == 2 && pos[1] == "new" => {
            let Some(out) = opt.get("out") else {
                die("--out <키 파일> — 키는 화면에 찍지 않고 새 파일(0600)에만 쓴다")
            };
            let kid = atom_relay::sig::write_new_key(std::path::Path::new(out))
                .unwrap_or_else(|e| die(&e.msg));
            println!("sig-key {kid} → {out}");
        }
        Some("mark") if pos.len() == 3 => {
            let db = open_existing(&opt);
            let res = match pos[1].as_str() {
                "ok" => {
                    let u = pos[2]
                        .parse::<i64>()
                        .unwrap_or_else(|_| die("upto는 수"));
                    db.backup_mark(now_ms(), true, Some(u), "ok")
                }
                "fail" => db.backup_mark(now_ms(), false, None, &pos[2]),
                _ => die("backup mark ok <upto> | fail <사유 코드>"),
            };
            res.unwrap_or_else(|e| die(&e.msg));
            println!("ok");
        }
        Some("status") if pos.len() == 1 => {
            let db = open_existing(&opt);
            match db.backup_status(now_ms()).unwrap_or_else(|e| die(&e.msg)) {
                None => println!("백업 기록 없음"),
                Some(b) => println!(
                    "last_ok_ts {} lag_s {} failing {}",
                    b.last_ok_ts.map(|v| v.to_string()).unwrap_or_else(|| "없음".into()),
                    b.lag_s,
                    b.failing
                ),
            }
        }
        _ => die("사용법: atom-relay backup export --dir <사본> [--sig-key 키] | mark ok <upto>|fail <사유> | status (--db relay.db) | key new --out 키 파일"),
    }
}

/// `atom-relay snapshot --db relay.db --out 파일` — 관리자 화면용 읽기 전용 스냅숏(토큰 표 제외, 원자 교체).
fn snapshot_cmd(args: &[String]) {
    let (pos, opt) = parse(args, &["db", "out"]);
    let (Some(db), Some(out), true) = (opt.get("db"), opt.get("out"), pos.is_empty()) else {
        die("사용법: atom-relay snapshot --db relay.db --out 스냅숏 파일")
    };
    match atom_relay::snapshot::snapshot(std::path::Path::new(db), std::path::Path::new(out)) {
        Ok(r) => println!("snapshot msgs {} atts {}", r.msgs, r.atts),
        Err(e) => die(&format!("{} ({})", e.msg, e.code)),
    }
}

/// `bridge export --db --dir <relay-live 사본> [--after seq]` (서버 → git) · `bridge alarm --db --code <코드> --count N` (사람에게 닿는 경보, RELAY-BRIDGE).
fn bridge(args: &[String]) {
    let (pos, opt) = parse(args, &["db", "dir", "after", "code", "count"]);
    match pos.as_slice() {
        [c] if c == "export" => {
            let db = open_existing(&opt);
            let Some(dir) = opt.get("dir") else { die("--dir <relay-live 사본>") };
            let after = opt
                .get("after")
                .map(|a| a.parse::<i64>().unwrap_or_else(|_| die("--after는 수")))
                .unwrap_or(0);
            let r = db
                .bridge_export(std::path::Path::new(dir), after)
                .unwrap_or_else(|e| die(&format!("{} ({})", e.msg, e.code)));
            println!(
                "upto {} lines {} atts {} skipped {} conflicts {}",
                r.upto, r.lines, r.atts, r.skipped, r.conflicts
            );
        }
        [c] if c == "alarm" => {
            let mut db = open_existing(&opt);
            let code = opt.get("code").map(String::as_str).unwrap_or_else(|| die("--code <코드>"));
            let count = opt
                .get("count")
                .map(|v| v.parse::<u32>().unwrap_or_else(|_| die("--count는 수")))
                .unwrap_or(1);
            let id = db
                .bridge_alarm(code, count, now_ms())
                .unwrap_or_else(|e| die(&format!("{} ({})", e.msg, e.code)));
            println!("alarm {id}");
        }
        _ => die("사용법: atom-relay bridge export --db relay.db --dir <사본> [--after seq] | bridge alarm --db relay.db --code <코드> --count N"),
    }
}

fn restore(args: &[String]) {
    let flags = ["--trust-server-lines", "--lenient"];
    let trust = args.iter().any(|a| a == "--trust-server-lines");
    let lenient = args.iter().any(|a| a == "--lenient");
    let rest: Vec<String> = args
        .iter()
        .filter(|a| !flags.contains(&a.as_str()))
        .cloned()
        .collect();
    let (pos, opt) = parse(
        &rest,
        &[
            "db",
            "from",
            "sig-key",
            "accept-accts",
            "only-list",
            "max-file",
            "max-total",
        ],
    );
    if !pos.is_empty() {
        die("restore: 남는 인자");
    }
    let Some(from) = opt.get("from") else {
        die("--from <백업 사본 폴더>")
    };
    let key = opt.get("sig-key").map(|k| load_key(k, None));
    let accept = opt.get("accept-accts").cloned();
    if let Some(a) = &accept {
        if a.is_empty() || !a.chars().all(atom_relay::rules::acct_ok) {
            die("--accept-accts는 계정 대문자 글자들(예 CD)");
        }
    }
    let only: Option<std::collections::HashSet<String>> = opt.get("only-list").map(|f| {
        let t = std::fs::read(f).unwrap_or_else(|_| die("--only-list 파일을 읽을 수 없다"));
        if t.len() > 4 * 1024 * 1024 {
            die("--only-list가 너무 크다");
        }
        String::from_utf8_lossy(&t)
            .lines()
            .filter(|l| !l.is_empty())
            .map(str::to_string)
            .collect()
    });
    let num = |k: &str, d: u64| -> u64 {
        opt.get(k)
            .map(|v| v.parse::<u64>().unwrap_or_else(|_| die("크기는 수")))
            .unwrap_or(d)
    };
    let mut db = open_db(&opt);
    let r = db
        .restore_with(
            std::path::Path::new(from),
            now_ms(),
            &RestoreOpts {
                trust_server: trust,
                key: key.as_ref(),
                max_total: num("max-total", atom_relay::restore::MAX_TOTAL),
                max_file: num("max-file", atom_relay::restore::MAX_FILE),
                accept_accts: accept.as_deref(),
                lenient,
                only: only.as_ref(),
            },
        )
        .unwrap_or_else(|e| die(&e.msg));
    println!(
        "restored lines {} atts {} same {} ignored {} skipped_server {} verified {} bad_sig {} hb {} hb_bad {}",
        r.lines, r.atts, r.same, r.ignored, r.skipped_server, r.verified, r.bad_sig, r.hb, r.hb_bad
    );
    if lenient || accept.is_some() {
        println!(
            "bridge-restore quarantined {} rejected_acct {} forged_server {}",
            r.quarantined, r.rejected_acct, r.skipped_server
        );
        for q in &r.quarantine_log {
            eprintln!("relay-bridge: 격리 — {q}");
        }
    }
}

fn serve(args: &[String]) {
    let (pos, opt) = parse(
        args,
        &["db", "listen", "addr-file", "rate-write", "rate-read"],
    );
    if !pos.is_empty() {
        die("serve: 남는 인자");
    }
    let db = open_db(&opt);
    let num = |k: &str, d: u32| -> u32 {
        opt.get(k)
            .map(|v| {
                v.parse::<u32>()
                    .unwrap_or_else(|_| die(&format!("--{k}는 수")))
            })
            .unwrap_or(d)
    };
    let limits = Limits {
        write_per_min: num("rate-write", 30),
        read_per_min: num("rate-read", 600),
    };
    let listen = opt
        .get("listen")
        .cloned()
        .unwrap_or_else(|| "127.0.0.1:8791".into());
    let state = AppState::new(db, Arc::new(now_ms), limits);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|_| die("런타임을 만들 수 없다"));
    rt.block_on(async move {
        let l = tokio::net::TcpListener::bind(&listen)
            .await
            .unwrap_or_else(|_| die("주소에 붙을 수 없다"));
        let addr = l.local_addr().map(|a| a.to_string()).unwrap_or_default();
        if let Some(f) = opt.get("addr-file") {
            if std::fs::write(f, &addr).is_err() {
                die("--addr-file을 쓸 수 없다");
            }
        }
        eprintln!(
            "atom-relay: {addr} /relay/v1 대기(쓰기 분당 {}, 읽기 분당 {})",
            limits.write_per_min, limits.read_per_min
        );
        // Ctrl-C·SIGTERM(컨테이너 정지)에 진행 중인 요청을 마치고 끝낸다
        let closer = state.clone();
        let shutdown = async move {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                match signal(SignalKind::terminate()) {
                    Ok(mut term) => {
                        tokio::select! {
                            _ = tokio::signal::ctrl_c() => {}
                            _ = term.recv() => {}
                        }
                    }
                    Err(_) => {
                        let _ = tokio::signal::ctrl_c().await;
                    }
                }
            }
            #[cfg(not(unix))]
            {
                let _ = tokio::signal::ctrl_c().await;
            }
            // 기다리는 장기 폴링을 바로 돌려보낸다(감시는 다음 회차에 다시 붙는다)
            closer.close();
        };
        if axum::serve(l, router(state))
            .with_graceful_shutdown(shutdown)
            .await
            .is_err()
        {
            die("서버 오류");
        }
    });
}
