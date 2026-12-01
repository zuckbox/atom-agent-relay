//! 관리자 화면(admin-view)용 읽기 전용 스냅숏(RX-2j 안 A, `docs/areas/01-data/deploy/RX-2j-plan.md` 3절).
//!
//! - `relay.db`에서 **화면이 읽는 표만**(`KEEP`) 새 파일로 복사한다. 토큰 해시(`token`)·감사(`audit`)·`restored`·토론방 표는 **옮기지 않는다** —
//!   전체 사본을 만들고 지우는 방식이 아니라 처음부터 빈 파일에 골라 넣으므로 보이는 폴더에 토큰 해시가 잠깐도 놓이지 않는다.
//! - 원본은 읽기 전용(`mode=ro`)으로만 붙이고 한 읽기 트랜잭션 안에서 복사한다 — 쓰는 중이어도 표들이 같은 시점(WAL 스냅숏).
//! - 결과는 저널 방식 DELETE(WAL 아님 — 읽기 전용 마운트에서도 열린다)로 닫고, 같은 폴더의 임시 이름에 쓴 뒤 `rename`으로 **원자 교체**한다
//!   (읽는 쪽은 옛 파일 전체나 새 파일 전체만 본다).
use crate::db::RelayErr;
use rusqlite::{Connection, OpenFlags};
use std::path::Path;

/// 스냅숏에 남기는 표 — admin-view(`proj-api/src/relayview.rs`)이 읽는 표와 같다. `msg`·`att`는 필수(없으면 relay.db가 아님).
pub const KEEP: &[&str] = &["msg", "att", "roster", "watch_seen", "backup_run"];

#[derive(Debug, PartialEq, Eq)]
pub struct SnapshotReport {
    pub msgs: i64,
    pub atts: i64,
}

fn io(code: &'static str) -> impl Fn(std::io::Error) -> RelayErr {
    move |_| RelayErr::new(500, code, "스냅숏 파일 처리 실패")
}

/// URI 파일 이름용 퍼센트 인코딩(영숫자·`/._-`만 그대로).
fn uri_path(p: &str) -> String {
    let mut s = String::from("file:");
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"/._-".contains(&b) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s.push_str("?mode=ro");
    s
}

/// `src`(relay.db)의 스냅숏을 `out`에 원자 교체로 쓴다.
pub fn snapshot(src: &Path, out: &Path) -> Result<SnapshotReport, RelayErr> {
    match std::fs::symlink_metadata(src) {
        Ok(m) if m.is_file() => {}
        _ => return Err(RelayErr::new(404, "no_db", "relay.db가 없다")),
    }
    let dir = out.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = out
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| RelayErr::new(400, "bad_out", "--out 이름"))?;
    let prefix = format!(".{name}.tmp-");
    // 지난 회차가 죽으며 남긴 임시 파일 정리(쓰는 쪽은 relay-backup 하나).
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_name().to_str().is_some_and(|n| n.starts_with(&prefix)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let tmp = dir.join(format!("{prefix}{}", std::process::id()));
    let r = build(src, &tmp);
    let rep = match r {
        Ok(rep) => rep,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };
    let fin = (|| -> Result<(), RelayErr> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)).map_err(io("snap_perm"))?;
        }
        std::fs::File::open(&tmp).and_then(|f| f.sync_all()).map_err(io("snap_sync"))?;
        std::fs::rename(&tmp, out).map_err(io("snap_rename"))?;
        if let Ok(d) = std::fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if let Err(e) = fin {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(rep)
}

fn build(src: &Path, tmp: &Path) -> Result<SnapshotReport, RelayErr> {
    let sp = src.to_str().ok_or_else(|| RelayErr::new(400, "bad_db", "--db 경로"))?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let c = Connection::open_with_flags(tmp, flags)?;
    c.busy_timeout(std::time::Duration::from_secs(5))?;
    c.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA secure_delete = ON;")?;
    c.execute("ATTACH DATABASE ?1 AS src", [uri_path(sp)])?;
    let list = KEEP.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(",");
    let defs = |kind: &str| -> Result<Vec<(String, String)>, RelayErr> {
        let mut st = c.prepare(&format!(
            "SELECT name, sql FROM src.sqlite_master WHERE type = '{kind}' AND sql IS NOT NULL AND {} IN ({list}) ORDER BY rowid",
            if kind == "table" { "name" } else { "tbl_name" }
        ))?;
        let v = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    };
    // 한 트랜잭션 = 원본의 한 읽기 시점(첫 SELECT부터 COMMIT까지).
    c.execute_batch("BEGIN")?;
    let tables = defs("table")?;
    if !["msg", "att"].iter().all(|n| tables.iter().any(|(t, _)| t == n)) {
        let _ = c.execute_batch("ROLLBACK");
        return Err(RelayErr::new(400, "not_relay_db", "relay.db 모양이 아니다"));
    }
    for (t, sql) in &tables {
        c.execute_batch(sql)?;
        c.execute_batch(&format!("INSERT INTO main.{t} SELECT * FROM src.{t}"))?;
    }
    for (_, sql) in defs("index")? {
        c.execute_batch(&sql)?;
    }
    c.execute_batch("COMMIT")?;
    let n = |t: &str| -> Result<i64, RelayErr> { Ok(c.query_row(&format!("SELECT count(*) FROM main.{t}"), [], |r| r.get(0))?) };
    let rep = SnapshotReport { msgs: n("msg")?, atts: n("att")? };
    c.execute_batch("DETACH DATABASE src")?;
    let ok: String = c.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if ok != "ok" {
        return Err(RelayErr::new(500, "snap_check", "스냅숏 점검 실패"));
    }
    c.close().map_err(|_| RelayErr::new(500, "snap_close", "스냅숏 닫기 실패"))?;
    Ok(rep)
}
