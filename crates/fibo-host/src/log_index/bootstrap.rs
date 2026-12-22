//! The first walk of every log folder a runtime has not looked through yet.
use super::*;

impl Index {
    pub fn bootstrap(&mut self) -> io::Result<()> {
        self.bootstrap_with(|_| Ok(()))
    }
    /// [`Self::bootstrap`], calling `between` after each folder: a first walk takes a minute
    /// or more, and what changes meanwhile need not wait for it.
    pub fn bootstrap_with(
        &mut self,
        mut between: impl FnMut(&mut Self) -> io::Result<()>,
    ) -> io::Result<()> {
        // Kept in the table for when they can be read; passed over for the rest of this walk.
        let mut unreadable = std::collections::HashSet::new();
        loop {
            let dir = self.next_scan_dir(&unreadable)?;
            let Some((path, runtime)) = dir else {
                // Each start: what an older index kept of the logs it saw removed (#607).
                self.forget_left_behind()?;
                // Content is a newly introduced object. Seed only cached recent identities that
                // have no projection, once, without another directory walk or replacing cursors.
                let missing = {
                    let mut q=self.db.prepare("SELECT runtime,path FROM log_files WHERE updated>=?1 AND NOT EXISTS(SELECT 1 FROM session_content WHERE session_content.path=log_files.path AND json_extract(parser,'$._rules')=?2)").map_err(err)?;
                    let rows = q
                        .query_map(
                            [
                                fibo_core::content::now()
                                    .saturating_sub(self.recent_days.saturating_mul(86400))
                                    as i64,
                                i64::from(crate::content::RULES),
                            ],
                            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                        )
                        .map_err(err)?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(err)?
                };
                for (runtime, path) in missing {
                    self.update(agent(&runtime)?, Path::new(&path), true)?;
                }
                return Ok(());
            };
            let agent = agent(&runtime)?;
            self.counts.directories += 1;
            let mut children = vec![];
            match fs::read_dir(&path) {
                Ok(entries) => {
                    for entry in entries {
                        let entry = entry?;
                        let kind = entry.file_type()?;
                        if kind.is_dir() {
                            if crate::agents::adapter(agent).descend(&entry.path()) {
                                children.push(entry.path());
                            }
                        } else if kind.is_file()
                            && crate::agents::adapter(agent).is_transcript(&entry.path())
                        {
                            self.update(agent, &entry.path(), true)?;
                        }
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) if deletion::unreadable(Path::new(&path), &e) => {
                    unreadable.insert(path);
                    continue;
                }
                Err(e) => return Err(e),
            }
            let tx = Self::immediate_tx(&mut self.db)?;
            for child in children {
                tx.execute(
                    "INSERT OR IGNORE INTO log_scan_dirs VALUES(?1,?2)",
                    params![child.to_string_lossy(), runtime],
                )
                .map_err(err)?;
            }
            tx.execute("DELETE FROM log_scan_dirs WHERE path=?1", [path])
                .map_err(err)?;
            tx.commit().map_err(err)?;
            self.counts.writes += 1;
            between(self)?;
        }
    }

    fn next_scan_dir(
        &self,
        passed: &std::collections::HashSet<String>,
    ) -> io::Result<Option<(String, String)>> {
        let mut q = self
            .db
            .prepare_cached("SELECT path,runtime FROM log_scan_dirs")
            .map_err(err)?;
        let mut rows = q.query([]).map_err(err)?;
        while let Some(row) = rows.next().map_err(err)? {
            let path: String = row.get(0).map_err(err)?;
            if !passed.contains(&path) {
                return Ok(Some((path, row.get(1).map_err(err)?)));
            }
        }
        Ok(None)
    }
}
