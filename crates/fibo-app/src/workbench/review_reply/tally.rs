//! How many replies went out from 逐个验收, kept on this machine to decide after two weeks
//! whether the box stays (scripts/review-reply-share.py reads it). One line each: when, whether
//! the session was on another machine, whether its reply had asked something. No words, no names.
use gpui::App;
use std::io::Write;

fn line(at: u64, remote: bool, asked: bool) -> String {
    format!("{{\"at\":{at},\"remote\":{remote},\"asked\":{asked}}}\n")
}

pub(super) fn add(remote: bool, asked: bool, cx: &App) {
    let Some(dir) = fibo_core::agent::config_dir() else {
        return;
    };
    let line = line(fibo_core::content::now(), remote, asked);
    cx.background_executor()
        .spawn(async move {
            let written = std::fs::create_dir_all(&dir).and_then(|()| {
                std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(dir.join("review-replies.jsonl"))?
                    .write_all(line.as_bytes())
            });
            if let Err(e) = written {
                log::warn!("counting a review reply: {e}");
            }
        })
        .detach();
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_line_says_when_and_where_and_nothing_that_was_said() {
        assert_eq!(
            super::line(7, true, false),
            "{\"at\":7,\"remote\":true,\"asked\":false}\n"
        );
    }
}
