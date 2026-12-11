use super::super::Vt;
use libghostty_vt::kitty::graphics::PlacementIterator;
use std::sync::{Arc, Mutex};

/// A 1×1 red PNG, as the kitty protocol's own example sends it.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGP4z8DwHwAFAAH/iZk9HQAAAABJRU5ErkJggg==";

fn placements(vt: &Vt) -> usize {
    let graphics = vt.terminal().kitty_graphics().unwrap();
    let mut iter = PlacementIterator::new().unwrap();
    let mut placements = iter.update(&graphics).unwrap();
    let mut n = 0;
    while placements.next().is_some() {
        n += 1;
    }
    n
}

fn replies(vt: &mut Vt) -> Arc<Mutex<Vec<u8>>> {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&got);
    vt.on_reply(move |bytes| sink.lock().unwrap().extend_from_slice(bytes))
        .unwrap();
    got
}

#[test]
fn the_daemon_says_it_draws_pictures_and_keeps_one_sent_inline() {
    let mut vt = Vt::new(80, 24).unwrap();
    let got = replies(&mut vt);
    // Grok and kitten icat ask before sending: a=q loads the picture without keeping it.
    vt.feed(format!("\x1b_Gi=31,a=q,t=d,f=100;{PNG}\x1b\\").as_bytes());
    assert_eq!(
        String::from_utf8_lossy(&got.lock().unwrap()),
        "\x1b_Gi=31;OK\x1b\\"
    );
    assert_eq!(placements(&vt), 0);
    // Codex's own startup probe (openai/codex#65322): one raw RGB pixel.
    got.lock().unwrap().clear();
    vt.feed(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
    assert_eq!(
        String::from_utf8_lossy(&got.lock().unwrap()),
        "\x1b_Gi=31;OK\x1b\\"
    );
    // Codex's form: transmit and show at the cursor, c×r cells, cursor left in place.
    vt.feed(format!("\x1b_Ga=T,t=d,f=100,c=4,r=2,q=2,i=7,C=1;{PNG}\x1b\\").as_bytes());
    assert_eq!(placements(&vt), 1);
}

#[test]
fn a_file_the_program_names_is_not_read() {
    let mut vt = Vt::new(80, 24).unwrap();
    let got = replies(&mut vt);
    let path = std::env::temp_dir().join(format!("fibo-kitty-{}.png", std::process::id()));
    use base64::Engine as _;
    std::fs::write(
        &path,
        base64::engine::general_purpose::STANDARD
            .decode(PNG)
            .unwrap(),
    )
    .unwrap();
    let name = base64::engine::general_purpose::STANDARD.encode(path.to_string_lossy().as_bytes());
    vt.feed(format!("\x1b_Gi=9,a=T,t=f,f=100;{name}\x1b\\").as_bytes());
    let _ = std::fs::remove_file(&path);
    assert_eq!(placements(&vt), 0);
    assert!(!String::from_utf8_lossy(&got.lock().unwrap()).contains("OK"));
}

#[test]
fn a_restored_terminal_takes_pictures_and_resizing_keeps_the_cell() {
    let mut vt = Vt::new(80, 24).unwrap();
    vt.set_cell_pixels((16, 34)).unwrap();
    let mut vt = Vt::restore(&vt.snapshot().unwrap()).unwrap();
    vt.set_cell_pixels((16, 34)).unwrap();
    vt.resize(100, 30).unwrap();
    assert_eq!(vt.cell_pixels(), (16, 34));
    vt.feed(format!("\x1b_Ga=T,t=d,f=100,q=2;{PNG}\x1b\\").as_bytes());
    assert_eq!(placements(&vt), 1);
}
