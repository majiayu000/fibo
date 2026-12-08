use super::*;

/// The heading's number is this machine's, the one the status bar and the sidebar's foot
/// say (#520); other computers' cards are named apart rather than added in.
#[test]
fn the_heading_names_other_computers_apart() {
    let words = |here, elsewhere| heading_words(Unfinished { here, elsewhere });
    assert_eq!(words(3, 0), "3 个没收尾 · Esc 回到工作区");
    assert_eq!(
        words(3, 2),
        "本机 3 个没收尾 · 其他电脑 2 个 · Esc 回到工作区"
    );
}
