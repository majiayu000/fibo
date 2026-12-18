use fibo_platform::log_file::{FileLog, Stderr, aside, line};
use log::Level;

fn read(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

#[test]
fn a_line_has_time_level_pid_and_short_target_and_indents_what_follows() {
    let text = line(Level::Warn, "fibo_host::relay::connect", "first\nsecond\n");
    let re = regex::Regex::new(
        r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d\.\d{3} W \d+ relay::connect: first\n  second\n$",
    )
    .unwrap();
    assert!(re.is_match(&text), "{text:?}");
    assert!(line(Level::Error, "rustls::conn", "x").contains(" E "));
    assert!(line(Level::Error, "rustls::conn", "x").contains(" rustls::conn: x"));
}

#[test]
fn repeated_lines_are_counted_not_written() {
    let dir = crate::scratch("log-repeats");
    let path = dir.join("host.log");
    let log = FileLog::open(&path, Stderr::Keep).unwrap();
    for _ in 0..1000 {
        log.write(Level::Debug, "relay", "device left");
    }
    log.write(Level::Info, "relay", "connected");
    log.write(Level::Info, "relay", "connected");
    log.flush_repeats();
    let text = read(&path);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert!(lines[0].ends_with("relay: device left"));
    assert!(lines[1].ends_with("(previous line repeated 999 more times)"));
    assert!(lines[2].ends_with("relay: connected"));
    assert!(lines[3].ends_with("(previous line repeated 1 more times)"));
}

#[test]
fn a_full_log_moves_aside_and_keeps_one_older_file() {
    let dir = crate::scratch("log-rotate");
    let path = dir.join("host.log");
    std::fs::write(&path, "an older build's line without a time\n").unwrap();
    let log = FileLog::with_limit(&path, Stderr::Keep, 200).unwrap();
    for i in 0..20 {
        log.write(Level::Info, "t", &format!("line {i}"));
    }
    assert_eq!(aside(&path), dir.join("host.1.log"));
    let names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| !n.ends_with(".lock"))
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(read(&path).len() < 200 + 80);
    assert!(read(&path).contains("t: line 19"));
    assert!(read(&aside(&path)).len() >= 200);
}

/// A host handing over: both write to one path, and whichever moves it aside, the other's
/// next line goes to the new file, never into the one just set aside.
#[test]
fn a_second_writer_follows_the_file_another_moved_aside() {
    let dir = crate::scratch("log-two-writers");
    let path = dir.join("host.log");
    let old = FileLog::with_limit(&path, Stderr::Keep, 300).unwrap();
    let new = FileLog::with_limit(&path, Stderr::Keep, 300).unwrap();
    for i in 0..10 {
        new.write(Level::Info, "new", &format!("line {i}"));
    }
    old.write(Level::Info, "old", "handed over");
    assert!(read(&path).contains("old: handed over"), "{}", read(&path));
    assert!(!read(&aside(&path)).contains("old: handed over"));
    // The other way round: the old one moves it, the new one follows.
    for i in 0..10 {
        old.write(Level::Info, "old", &format!("more {i}"));
    }
    new.write(Level::Info, "new", "after");
    assert!(read(&path).contains("new: after"));
}
