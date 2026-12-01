//! 시험 도우미(BACKLOG N33). 시험만 쓴다(각 크레이트 `[dev-dependencies]`).
//!
//! 시험이 `std::env::temp_dir()` 밑에 만든 폴더를 지우지 않아 수천 개·수 GB가 쌓여 디스크가 찼다(2026-11-19).
//! [`TempDir`]·[`TempPath`]는 값이 사라질 때(시험이 끝나거나 실패로 풀릴 때) 폴더를 통째로 지운다.
//!
//! - 이름은 예전과 같은 `<이름>`(보통 `atom-<크레이트>-<이름>-<pid>`)이라 실패 문구·로그의 경로가 그대로다.
//!   같은 이름 폴더가 남아 있으면 먼저 지우고 새로 만든다(예전 도우미와 같은 동작).
//! - **진단용으로 남기려면 `RELAY_KEEP_TMP=1`**: 지우지 않고 남긴 경로를 표준 오류에 찍는다.
//! - 값은 `Deref<Target = PathBuf>`라 `&guard`를 `&Path`·`&PathBuf` 자리에 그대로 넘길 수 있다.
//!   **값 자체를 넘기면(이동) 그 자리에서 지워질 수 있으니** 경로가 필요하면 `&guard`·`guard.to_path_buf()`를 쓴다.
//!   오래 사는 런타임·서버가 DB를 쓰는 시험은 가드를 그보다 먼저 선언해(나중에 drop) 시험 끝까지 붙들어 둔다.

use std::ops::Deref;
use std::path::{Path, PathBuf};

/// 남겨 둘지(진단용). `RELAY_KEEP_TMP`가 비어 있지 않고 `0`이 아니면 남긴다.
pub fn keep_tmp() -> bool {
    std::env::var("RELAY_KEEP_TMP").map(|v| !v.is_empty() && v != "0").unwrap_or(false)
}

/// 끝나면 지워지는 임시 폴더.
#[derive(Debug)]
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// `std::env::temp_dir()/<name>`을 비운 채로 새로 만든다.
    pub fn new(name: impl AsRef<str>) -> Self {
        Self::new_in(std::env::temp_dir(), name)
    }

    /// `<base>/<name>`을 비운 채로 새로 만든다(예: 메모리 파일 시스템 `/dev/shm`).
    pub fn new_in(base: impl AsRef<Path>, name: impl AsRef<str>) -> Self {
        let path = base.as_ref().join(name.as_ref());
        let _ = std::fs::remove_dir_all(&path);
        if let Err(e) = std::fs::create_dir_all(&path) {
            panic!("임시 폴더를 만들 수 없음 {}: {e}", path.display());
        }
        Self { path }
    }

    /// 폴더 경로.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 이 폴더 안의 파일 하나를 가리키는 가드(폴더 가드를 품는다). 예: `TempDir::new(..).file("atom.db")`.
    pub fn file(self, name: impl AsRef<Path>) -> TempPath {
        TempPath { path: self.path.join(name), dir: self }
    }
}

impl Deref for TempDir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.path
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// `&guard`를 `impl Into<PathBuf>` 자리에 넘길 수 있게(예전 `&PathBuf`와 같이).
impl AsRef<std::ffi::OsStr> for TempDir {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if keep_tmp() {
            eprintln!("RELAY_KEEP_TMP: 임시 폴더를 남김 {}", self.path.display());
            return;
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// 임시 폴더 안의 파일 경로(보통 DB). 값이 사라지면 폴더째 지운다.
#[derive(Debug)]
pub struct TempPath {
    path: PathBuf,
    dir: TempDir,
}

impl TempPath {
    /// 품고 있는 폴더.
    pub fn dir(&self) -> &TempDir {
        &self.dir
    }
}

impl Deref for TempPath {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf {
        &self.path
    }
}

impl AsRef<Path> for TempPath {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

/// `&guard`를 `impl Into<PathBuf>` 자리에 넘길 수 있게(예전 `&PathBuf`와 같이).
impl AsRef<std::ffi::OsStr> for TempPath {
    fn as_ref(&self) -> &std::ffi::OsStr {
        self.path.as_os_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_on_drop_and_recreated_empty() {
        let name = format!("relay-testutil-self-{}", std::process::id());
        let d = TempDir::new(&name);
        std::fs::write(d.join("x"), "1").unwrap_or_else(|e| panic!("{e}"));
        let dir = d.to_path_buf();
        drop(d);
        if !keep_tmp() {
            assert!(!dir.exists(), "drop하면 지운다");
        }
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.join("x"), "1").unwrap_or_else(|e| panic!("{e}"));
        let f = TempDir::new(&name).file("atom.db");
        assert!(!f.dir().join("x").exists(), "같은 이름이 남아 있으면 비우고 다시 만든다");
        assert_eq!(f.file_name().and_then(|s| s.to_str()), Some("atom.db"));
        assert_eq!(f.parent(), Some(dir.as_path()));
        drop(f);
        if !keep_tmp() {
            assert!(!dir.exists(), "파일 가드도 폴더째 지운다");
        }
    }
}
