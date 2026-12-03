use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};

/// One log record at most. Real tool results peak around 700 KB.
pub const MOST_LINE: u64 = 32 << 20;

/// The raw log, opened once per reply; every line is checked to be the file it was read from.
pub struct ToolLogReader {
    lines: BufReader<File>,
    inode: u64,
    /// A line just read was past [`MOST_LINE`]: there, but not to be read.
    pub too_long: bool,
}
impl ToolLogReader {
    pub fn open(path: &str) -> Option<Self> {
        let file = File::open(path).ok()?;
        let inode = fibo_platform::fs::open_file_id(&file).ok()?.inode;
        Some(Self {
            lines: BufReader::with_capacity(1 << 16, file),
            inode,
            too_long: false,
        })
    }
    /// The JSON line at `offset`; `None` when the file is not the one it was read from.
    pub fn line(&mut self, inode: u64, offset: u64) -> Option<Value> {
        if inode != self.inode {
            return None;
        }
        self.lines.seek(SeekFrom::Start(offset)).ok()?;
        let mut line = Vec::new();
        (&mut self.lines)
            .take(MOST_LINE)
            .read_until(b'\n', &mut line)
            .ok()?;
        if line.len() as u64 == MOST_LINE && !line.ends_with(b"\n") {
            self.too_long = true;
            return None;
        }
        serde_json::from_slice(&line).ok()
    }
}
