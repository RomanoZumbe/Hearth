//! Log files for services that have no journal (Windows): one file per day,
//! `<name>-YYYY-MM-DD.log` in a folder, the last [`KEEP`] days kept.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Days of logs kept.
pub const KEEP: usize = 7;

/// A writer that starts a new file each day (UTC) and removes old ones.
pub struct DailyFile {
    dir: PathBuf,
    name: String,
    day: i64,
    file: Option<File>,
}

/// The civil date (UTC) of a day number since 1970-01-01.
fn ymd(days: i64) -> (i64, u32, u32) {
    // Howard Hinnant's days-to-civil
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn today() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64 / 86_400).unwrap_or(0)
}

impl DailyFile {
    pub fn new(dir: &Path, name: &str) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        Ok(Self { dir: dir.to_path_buf(), name: name.to_string(), day: -1, file: None })
    }

    fn path(&self, day: i64) -> PathBuf {
        let (y, m, d) = ymd(day);
        self.dir.join(format!("{}-{y:04}-{m:02}-{d:02}.log", self.name))
    }

    fn roll(&mut self) -> std::io::Result<()> {
        let day = today();
        if self.file.is_some() && day == self.day {
            return Ok(());
        }
        self.file = Some(std::fs::OpenOptions::new().create(true).append(true).open(self.path(day))?);
        self.day = day;
        // older files beyond the last KEEP days go
        let prefix = format!("{}-", self.name);
        let mut old: Vec<PathBuf> = std::fs::read_dir(&self.dir)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".log")))
            .collect();
        old.sort();
        let n = old.len().saturating_sub(KEEP);
        for p in &old[..n] {
            let _ = std::fs::remove_file(p);
        }
        Ok(())
    }
}

impl Write for DailyFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.roll()?;
        self.file.as_mut().expect("rolled").write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.as_mut().map_or(Ok(()), |f| f.flush())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_files() {
        assert_eq!(ymd(0), (1970, 1, 1));
        assert_eq!(ymd(20_422), (2025, 11, 30));
        assert_eq!(ymd(11_016), (2000, 2, 29));
        let dir = std::env::temp_dir().join(format!("hearth-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for d in 1..=9 {
            std::fs::write(dir.join(format!("hearth-2020-01-0{d}.log")), "old").unwrap();
        }
        let mut f = DailyFile::new(&dir, "hearth").unwrap();
        writeln!(f, "hello").unwrap();
        let names: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), KEEP, "{names:?}");
        assert!(std::fs::read_to_string(f.path(today())).unwrap().contains("hello"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
