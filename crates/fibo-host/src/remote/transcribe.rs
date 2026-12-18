//! `transcribe`: a phone's recording (base64 `audio`, AAC from the phone's own recorder: ADTS from Android, read again as it grows, MP4 from iOS)
//! turned into text on this computer, for a phone whose system has no speech recognition it
//! lends to apps (2026-11-28: an OPPO with none). `ffmpeg` makes 16 kHz mono WAV of it and
//! `whisper-cli` (whisper.cpp) with the model in the runtime's `models` reads it. Nothing leaves
//! the computer. `hello` lists the op only where both programs and the model are there.
use super::text;
use base64::Engine;
use serde_json::{json, Value};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";
/// Maximum wall time for one `ffmpeg` or `whisper-cli` invocation.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);
/// Maximum stdout / stderr bytes kept per child process.
const OUTPUT_LIMIT: usize = 256 * 1024;
const DRAIN: Duration = Duration::from_millis(200);
/// Skips what no one says: without it, a pause before speaking came back as a video's opening
/// credits (2026-11-28 phone: 「优优独播剧场——YoYo Television Series Exclusive」).
const VAD: &str = "ggml-silero-v5.1.2.bin";
/// Steers whisper to simplified Chinese with punctuation, and to the words said to an Agent.
const ZH_PROMPT: &str =
    "以下是普通话，用简体中文和标点。会提到 Claude、Codex、bun test、cargo、git、PR 这类编程词。请只回复结果。检查通知，跑一下测试。";

fn model(socket: &Path) -> PathBuf {
    socket.with_file_name("models").join(MODEL)
}

/// Both programs and the model are here: the phone may offer its microphone through this computer.
pub(super) fn available(socket: &Path) -> bool {
    model(socket).is_file()
        && crate::programs::find("ffmpeg").is_some()
        && crate::programs::find("whisper-cli").is_some()
}

pub(super) fn transcribe(socket: &Path, request: &Value) -> io::Result<Value> {
    let audio = base64::engine::general_purpose::STANDARD
        .decode(text(request, "audio")?)
        .map_err(|e| io::Error::other(t!("audio 不是 base64：{e}", e)))?;
    let english = request.get("lang").and_then(Value::as_str) == Some("en");
    let missing = || io::Error::other(t!("这台电脑还没装好语音识别"));
    let (ffmpeg, whisper) = (
        crate::programs::find("ffmpeg").ok_or_else(missing)?,
        crate::programs::find("whisper-cli").ok_or_else(missing)?,
    );
    let model = model(socket);
    if !model.is_file() {
        return Err(missing());
    }
    // One folder per recording, gone when it is read, whether or not that worked.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = socket
        .with_file_name("phone-voice")
        .join(format!("{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let vad = Some(socket.with_file_name("models").join(VAD)).filter(|v| v.is_file());
    let said = read(
        &dir,
        &audio,
        (&ffmpeg, &whisper, &model, vad.as_deref()),
        english,
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(json!({ "text": full_width(said?.trim()) }))
}

/// whisper puts ASCII `,` `?` `!` `:` `;` into Chinese now and then: next to a Chinese character
/// they become the full-width marks a phone keyboard would type.
fn full_width(text: &str) -> String {
    let chinese = |c: Option<char>| c.is_some_and(|c| ('\u{4e00}'..='\u{9fff}').contains(&c));
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    for (i, &c) in chars.iter().enumerate() {
        let wide = match c {
            ',' => '，',
            '?' => '？',
            '!' => '！',
            ':' => '：',
            ';' => '；',
            _ => c,
        };
        let near =
            chinese(i.checked_sub(1).map(|j| chars[j])) || chinese(chars.get(i + 1).copied());
        out.push(if near { wide } else { c });
    }
    out
}

fn read(
    dir: &Path,
    audio: &[u8],
    (ffmpeg, whisper, model, vad): (&Path, &Path, &Path, Option<&Path>),
    english: bool,
) -> io::Result<String> {
    let (m4a, wav) = (dir.join("in.m4a"), dir.join("in.wav"));
    std::fs::write(&m4a, audio)?;
    run(Command::new(ffmpeg)
        .args([
            "-loglevel",
            "error",
            "-y",
            "-protocol_whitelist",
            "file",
            "-i",
        ])
        .arg(&m4a)
        .args(["-ar", "16000", "-ac", "1"])
        .arg(&wav))?;
    let mut whisper = Command::new(whisper);
    whisper
        .arg("-m")
        .arg(model)
        .args(["-nt", "-np", "-sns", "-f"])
        .arg(&wav);
    if let Some(vad) = vad {
        // The default 30 ms of padding cut the first syllable off after a pause (「帮我…」 read as
        // 「我…」 on two phones, 2026-11-28); 300 ms keeps it.
        whisper
            .arg("--vad")
            .arg("-vm")
            .arg(vad)
            .args(["-vp", "300"]);
    }
    match english {
        true => whisper.args(["-l", "en"]),
        false => whisper.args(["-l", "zh", "--prompt", ZH_PROMPT]),
    };
    run(&mut whisper)
}

/// The program's output, or why it failed.
fn run(command: &mut Command) -> io::Result<String> {
    run_with_limits(command, COMMAND_TIMEOUT, OUTPUT_LIMIT)
}

fn collect_bounded(
    mut pipe: impl Read + Send + 'static,
    limit: usize,
) -> (Arc<Mutex<Vec<u8>>>, mpsc::Receiver<()>) {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let (done, closed) = mpsc::channel();
    let into = Arc::clone(&kept);
    std::thread::spawn(move || {
        let mut chunk = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut chunk) {
            if n == 0 {
                break;
            }
            let mut buf = into.lock().unwrap_or_else(|e| e.into_inner());
            let room = limit.saturating_sub(buf.len());
            if room > 0 {
                buf.extend_from_slice(&chunk[..n.min(room)]);
            }
        }
        let _ = done.send(());
    });
    (kept, closed)
}

fn run_with_limits(command: &mut Command, timeout: Duration, limit: usize) -> io::Result<String> {
    fibo_platform::process::no_console(command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let (mut child, group) = fibo_platform::process::Group::spawn(command)?;
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let (out, out_closed) = collect_bounded(stdout, limit);
    let (err, err_closed) = collect_bounded(stderr, limit);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                group.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    t!("语音识别失败：{last}", last = "timeout"),
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(e) => {
                group.kill();
                return Err(e);
            }
        }
    };
    group.kill();
    let drain_until = Instant::now() + DRAIN;
    for closed in [out_closed, err_closed] {
        let left = drain_until.saturating_duration_since(Instant::now());
        let _ = closed.recv_timeout(left);
    }
    let out_bytes = out.lock().map(|b| b.clone()).unwrap_or_default();
    let err_bytes = err.lock().map(|b| b.clone()).unwrap_or_default();
    if !status.success() {
        let why = String::from_utf8_lossy(&err_bytes);
        let last = why.lines().last().unwrap_or_default().to_owned();
        return Err(io::Error::other(t!("语音识别失败：{last}", last)));
    }
    Ok(String::from_utf8_lossy(&out_bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_the_model_the_op_is_not_offered_and_says_why() {
        let dir = std::env::temp_dir().join(format!("fibo-transcribe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("host.sock");
        assert!(!available(&socket));
        let err = transcribe(&socket, &json!({ "audio": "AAAA" })).unwrap_err();
        assert_eq!(err.to_string(), t!("这台电脑还没装好语音识别"));
        let bad = transcribe(&socket, &json!({ "audio": "not base64!" })).unwrap_err();
        assert!(bad.to_string().contains("base64"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn marks_beside_chinese_turn_full_width_and_english_keeps_its_own() {
        assert_eq!(
            full_width("失败了,改完再跑?好的!"),
            "失败了，改完再跑？好的！"
        );
        assert_eq!(
            full_width("Run it, then tell me: done?"),
            "Run it, then tell me: done?"
        );
    }

    #[test]
    fn child_timeout_and_output_limit_are_enforced() {
        let mut slow = if cfg!(windows) {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "ping -n 10 127.0.0.1 >nul"]);
            cmd
        } else {
            let mut cmd = Command::new(fibo_platform::shell::sh());
            cmd.args(["-c", "sleep 10"]);
            cmd
        };
        let started = Instant::now();
        let err = run_with_limits(&mut slow, Duration::from_millis(150), 1024).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(2));

        let mut noisy = if cfg!(windows) {
            let mut cmd = Command::new("cmd");
            cmd.args(["/C", "for /L %i in (1,1,100) do @echo aaaaaaaaaaaaaaaa"]);
            cmd
        } else {
            let mut cmd = Command::new(fibo_platform::shell::sh());
            cmd.args(["-c", "yes a | head -c 4096"]);
            cmd
        };
        let out = run_with_limits(&mut noisy, Duration::from_secs(5), 256).unwrap();
        assert_eq!(out.len(), 256);
    }
}
