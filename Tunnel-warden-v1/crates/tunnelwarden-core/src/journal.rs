// Copyright (C) 2026 Wilson Glasser and Oryxis contributors
// SPDX-License-Identifier: AGPL-3.0-or-later
// Source: crates/oryxis-app/src/logging.rs at
// 16ad2af83b424780ff60b6420a6c20a3b30c7143 (enable_at, rotate_if_oversized,
// DebugFileWriter). Modified 2026-11-30: instance-owned JSONL sink in the
// application data directory, continuous bounded rotation and export/reload.
// Keep the upstream append-only handle and failure isolation. Rotate during
// writes as well as boot: a single tunnel session can last several weeks.
use crate::dto::LogEntry;
use std::{
    fs::{File, OpenOptions},
    io::{self, BufRead, BufReader, Write},
    path::{Path, PathBuf},
};

pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;
pub const LOG_FILES: usize = 4;

pub struct Journal {
    path: PathBuf,
    file: Option<File>,
    bytes: u64,
    limit: u64,
    pub error: Option<String>,
}

impl Journal {
    pub fn open(path: PathBuf) -> Self {
        let mut sink = Self {
            path,
            file: None,
            bytes: 0,
            limit: MAX_LOG_BYTES,
            error: None,
        };
        if let Err(e) = sink.enable() {
            sink.error = Some(e.to_string());
        }
        sink
    }

    fn rotated_path(&self, index: usize) -> PathBuf {
        if index == 0 {
            self.path.clone()
        } else {
            self.path.with_extension(format!("jsonl.{index}"))
        }
    }

    fn enable(&mut self) -> io::Result<()> {
        if self.file.is_some() {
            return Ok(());
        }
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        self.bytes = std::fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0);
        self.file = Some(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?,
        );
        // Preserve a torn record, but start the next record on its own line.
        if self.bytes > 0 {
            use std::io::{Read, Seek, SeekFrom};
            let mut reader = File::open(&self.path)?;
            reader.seek(SeekFrom::End(-1))?;
            let mut last = [0u8; 1];
            reader.read_exact(&mut last)?;
            if last[0] != b'\n' {
                if let Some(file) = self.file.as_mut() {
                    file.write_all(b"\n")?;
                }
                self.bytes += 1;
            }
        }
        Ok(())
    }

    fn rotate_if_oversized(&mut self, next: usize) -> io::Result<()> {
        if self.bytes.saturating_add(next as u64) <= self.limit {
            return Ok(());
        }
        // Windows requires the append handle to close before renaming.
        self.file.take();
        for i in (1..LOG_FILES).rev() {
            let from = self.rotated_path(i - 1);
            let to = self.rotated_path(i);
            if to.exists() {
                std::fs::remove_file(&to)?;
            }
            if from.exists() {
                std::fs::rename(from, to)?;
            }
        }
        self.bytes = 0;
        self.enable()
    }

    pub fn append(&mut self, entry: &LogEntry) {
        let result = (|| -> io::Result<()> {
            let mut line = serde_json::to_vec(entry)?;
            line.push(b'\n');
            self.enable()?;
            self.rotate_if_oversized(line.len())?;
            if let Some(file) = self.file.as_mut() {
                file.write_all(&line)?;
                file.flush()?;
                self.bytes += line.len() as u64;
            }
            Ok(())
        })();
        // A full disk must never crash the app through its diagnostics.
        // Surface the error in exports rather than silently hiding lost writes.
        if let Err(e) = result {
            self.error = Some(e.to_string());
            self.file.take();
        }
    }

    pub fn read(&self) -> (Vec<LogEntry>, Vec<String>) {
        let mut entries = Vec::new();
        let mut issues = Vec::new();
        for i in (0..LOG_FILES).rev() {
            let path = self.rotated_path(i);
            match read_file(&path, self.limit) {
                Ok((mut lines, invalid)) => {
                    entries.append(&mut lines);
                    if invalid > 0 {
                        issues.push(format!(
                            "{}: {invalid} incomplete or invalid records",
                            path.file_name().unwrap_or_default().to_string_lossy()
                        ));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => issues.push(format!("Cannot read journal file {i}: {e}")),
            }
        }
        (entries, issues)
    }
}

fn read_file(path: &Path, limit: u64) -> io::Result<(Vec<LogEntry>, usize)> {
    use std::io::Read;
    let file = File::open(path)?;
    let mut entries = Vec::new();
    let mut invalid = 0;
    // Bounded even if a file was replaced externally or the last write tore.
    for line in BufReader::new(file.take(limit + 32_768)).lines() {
        match line
            .ok()
            .and_then(|l| serde_json::from_str::<LogEntry>(&l).ok())
        {
            Some(entry) => entries.push(entry),
            None => invalid += 1,
        }
    }
    Ok((entries, invalid))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn live_rotation_reload_and_torn_record_are_bounded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        let mut journal = Journal::open(path.clone());
        journal.limit = 600;
        for n in 0..30 {
            journal.append(&LogEntry {
                id: uuid::Uuid::new_v4(),
                timestamp: n.to_string(),
                level: "info".into(),
                tunnel_id: None,
                message: "fixture".into(),
                session_id: "prior-run".into(),
                source: "test".into(),
                fields: Default::default(),
            });
        }
        assert!(journal.error.is_none());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), LOG_FILES);
        for file in std::fs::read_dir(dir.path()).unwrap() {
            assert!(file.unwrap().metadata().unwrap().len() <= 600);
        }
        drop(journal);
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"{torn")
            .unwrap();
        let mut reopened = Journal::open(path);
        let (entries, issues) = reopened.read();
        assert_eq!(entries.last().unwrap().timestamp, "29");
        assert!(entries.len() < 30);
        assert_eq!(issues.len(), 1);
        let mut next = entries.last().unwrap().clone();
        next.id = uuid::Uuid::new_v4();
        next.message = "first record after restart".into();
        reopened.append(&next);
        let (entries, _) = reopened.read();
        assert_eq!(
            entries.last().unwrap().message,
            "first record after restart"
        );
    }
}
