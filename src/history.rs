//! What pureko removed, one line each, so you can always see what a run took away: yours, a
//! script's or an agent's. Kept in `platform::data_dir` (~/Library/Application Support/pureko on a
//! Mac), which pureko itself refuses to delete (see `guard`).

use crate::model::{Action, Item, printable};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// Past this the file becomes `history.1.log` (one older copy kept), so it never grows unbounded.
const MAX_BYTES: u64 = 1 << 20;

pub struct History {
    file: Option<Mutex<File>>,
    /// "terminal", or "no terminal" for a script or an agent.
    by: &'static str,
}

impl History {
    pub fn dir(home: &Path) -> PathBuf {
        crate::platform::data_dir(home)
    }

    /// Never fails: a history that can't be written must not stop a cleanup the user asked for.
    pub fn open(home: &Path, interactive: bool) -> Self {
        let dir = Self::dir(home);
        let path = dir.join("history.log");
        let file = fs::create_dir_all(&dir).ok().and_then(|()| {
            if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
                let _ = fs::rename(&path, dir.join("history.1.log"));
            }
            OpenOptions::new().create(true).append(true).open(&path).ok()
        });
        Self { file: file.map(Mutex::new), by: if interactive { "terminal" } else { "no terminal" } }
    }

    pub fn record(&self, item: &Item, error: Option<&str>) {
        let Some(Ok(mut file)) = self.file.as_ref().map(Mutex::lock) else { return };
        let what = match &item.action {
            Action::Remove | Action::RemovePicked => "deleted",
            Action::Empty | Action::AdminEmpty | Action::Logs => "emptied",
            Action::Trash => "trashed",
            Action::SetAside => "set aside",
            Action::TrimCargo { .. } => "trimmed target",
            Action::Forget(_) => "forgot permissions",
            Action::Run { .. } => "cleaned by its tool",
        };
        let outcome = error.map_or_else(|| "ok".to_string(), |e| format!("failed: {}", printable(e)));
        let _ = writeln!(
            file,
            "{}\t{what}\t{}\t{}\t{outcome}\t{}",
            utc_now(),
            item.bytes,
            self.by,
            printable(&item.path.display().to_string())
        );
    }
    /// Records a lifecycle event (such as an automatic set-aside expiry or a restore).
    #[cfg(unix)]
    pub fn record_event(&self, what: &str, bytes: u64, path: &Path, error: Option<&str>) {
        let Some(Ok(mut file)) = self.file.as_ref().map(Mutex::lock) else { return };
        let outcome = error.map_or_else(|| "ok".to_string(), |e| format!("failed: {}", printable(e)));
        let _ = writeln!(file, "{}\t{what}\t{bytes}\t{}\t{outcome}\t{}", utc_now(), self.by, printable(&path.display().to_string()));
    }
}

/// `2026-12-10T02:30:00Z`, without a date crate: days since 1970 to a civil date
/// (Howard Hinnant's `civil_from_days`).
fn utc_now() -> String {
    stamp(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

pub fn stamp(secs: u64) -> String {
    let (year, month, day, rest) = civil(secs);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z", rest / 3600, rest % 3600 / 60, rest % 60)
}

/// `2026-12-21`: date-only UTC string for human expiry notices.
#[cfg(any(unix, test))]
pub fn date_only(secs: u64) -> String {
    let (year, month, day, _) = civil(secs);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil(secs: u64) -> (u64, u64, u64, u64) {
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day, rest)
}

#[cfg(test)]
mod tests {
    use super::stamp;

    #[test]
    fn stamps_in_utc() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(stamp(951_868_799), "2000-02-29T23:59:59Z");
        assert_eq!(stamp(1_765_333_800), "2025-12-10T02:30:00Z");
    }
}
