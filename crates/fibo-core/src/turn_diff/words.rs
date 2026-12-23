//! What a turn's file says besides its diff, one wording for the window's 看改动 and the
//! phone's 这一轮.
use super::{Disk, FileSummary, TurnFile};

/// The line under the title: what about this file needs saying.
pub fn warning(file: &TurnFile) -> Option<&'static str> {
    if file.one_by_one {
        return Some(t!("这个文件中途被别的程序改过，这里按次显示每一次编辑。"));
    }
    match file.disk {
        Disk::Same => None,
        Disk::Changed if file.edits > 0 => Some(t!(
            "这是 Agent 当时的改动。文件后来又变了，和磁盘上的内容可能不一样。"
        )),
        Disk::Changed => None,
        Disk::Gone if file.edits > 0 => Some(t!("这个文件后来被删了。")),
        Disk::Gone => None,
    }
}

/// What to say instead of a diff, for a file with none to draw.
pub fn empty_words(summary: &FileSummary, file: Option<&TurnFile>) -> Option<&'static str> {
    if summary.edits == 0 {
        Some(t!("这个文件只有行数，没有改动内容"))
    } else if file.is_some_and(|f| f.edits == 0) {
        Some(t!("记录里已经找不到这个文件的改动"))
    } else if file.is_some_and(|f| f.hunks.is_empty()) {
        Some(t!("这一轮改完又改回去了，净改动为零"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_file_says_when_it_has_nothing_to_list() {
        let none = FileSummary::default();
        assert_eq!(
            empty_words(&none, None),
            Some("这个文件只有行数，没有改动内容")
        );
        let listed = FileSummary {
            edits: 2,
            ..Default::default()
        };
        assert_eq!(empty_words(&listed, None), None, "not read yet");
        let undone = TurnFile {
            edits: 2,
            ..Default::default()
        };
        assert_eq!(
            empty_words(&listed, Some(&undone)),
            Some("这一轮改完又改回去了，净改动为零")
        );
        let lost = TurnFile::default();
        assert_eq!(
            empty_words(&listed, Some(&lost)),
            Some("记录里已经找不到这个文件的改动")
        );
    }

    #[test]
    fn a_file_with_no_log_never_warns_about_the_disk() {
        let gone = TurnFile {
            disk: Disk::Gone,
            ..Default::default()
        };
        assert_eq!(warning(&gone), None);
        let edited = TurnFile {
            disk: Disk::Gone,
            edits: 1,
            ..Default::default()
        };
        assert!(warning(&edited).is_some());
    }
}
