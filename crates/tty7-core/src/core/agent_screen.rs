//! Who is working on the user's screen right now. Each worker keeps a file with
//! the time its claim runs out, so a crashed one lets go by itself.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub fn dir() -> Option<PathBuf> {
    crate::core::config::config_dir_path().map(|d| d.join("agent-screen"))
}

fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

pub fn claim(name: &str, long: Duration) -> std::io::Result<()> {
    let Some(dir) = dir() else { return Ok(()) };
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(name), (now() + long.as_millis()).to_string())
}

pub fn release(name: &str) {
    if let Some(dir) = dir() {
        let _ = std::fs::remove_file(dir.join(name));
    }
}

pub fn busy() -> bool {
    dir().is_some_and(|dir| busy_in(&dir, now()))
}

fn busy_in(dir: &std::path::Path, now: u128) -> bool {
    let Ok(files) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut busy = false;
    for file in files.flatten() {
        let until = std::fs::read_to_string(file.path()).ok();
        match until.and_then(|s| s.trim().parse::<u128>().ok()) {
            Some(until) if until > now => busy = true,
            // Half written files are left for the next look.
            Some(_) => drop(std::fs::remove_file(file.path())),
            None => {}
        }
    }
    busy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claim_holds_until_it_runs_out() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!busy_in(dir.path(), 5));
        std::fs::write(dir.path().join("a"), "10").unwrap();
        std::fs::write(dir.path().join("b"), "").unwrap();
        assert!(busy_in(dir.path(), 9));
        assert!(!busy_in(dir.path(), 10));
        assert!(!dir.path().join("a").exists());
        assert!(dir.path().join("b").exists());
    }
}
