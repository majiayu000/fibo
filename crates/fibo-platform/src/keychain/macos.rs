//! The same trusted tool opens each entry after independently signed App or host updates.
//! The value goes through standard input in hex because `security -w` can return
//! non-ASCII input as hex without marking it as such.
use super::StoreError;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

pub const AVAILABLE: bool = true;
const TOOL: &str = "/usr/bin/security";
/// `security -i` takes a longer line as two commands: the first stores a cut value, and the
/// second is echoed back as an unknown command with the rest of the secret in it.
const LINE_MAX: usize = 4096;

fn to_hex(value: &str) -> String {
    value.bytes().map(|b| format!("{b:02x}")).collect()
}
fn from_hex(text: &str) -> Option<String> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect();
    String::from_utf8(bytes?).ok()
}

/// Stores it through the tool's own prompt, so the value is on no command line. An existing
/// entry is removed first: updating one in place (`-U`) with an access list makes macOS put
/// up a password dialog, which a host running in the background must never do.
pub fn store(
    chain: Option<&Path>,
    service: &str,
    key: &str,
    value: &str,
) -> Result<(), StoreError> {
    let line = store_line(chain, service, key, value);
    // Checked first: what is refused must leave the stored value as it was.
    if line.len() > LINE_MAX {
        let around = line.len() - 2 * value.len();
        return Err(StoreError::TooLong {
            max: LINE_MAX.saturating_sub(around) / 2,
        });
    }
    remove(chain, service, key);
    let mut child = Command::new(TOOL)
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(StoreError::Start)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(line.as_bytes())
            .map_err(StoreError::Write)?;
    }
    let out = child.wait_with_output().map_err(StoreError::Write)?;
    // `security -i` exits 0 whatever its commands did: what it said is the only sign.
    let said = String::from_utf8_lossy(&out.stderr);
    if out.status.success() && !said.contains("security:") && !said.contains("error") {
        Ok(())
    } else {
        Err(StoreError::Rejected(said.trim().to_owned()))
    }
}

fn store_line(chain: Option<&Path>, service: &str, key: &str, value: &str) -> String {
    // Plugin ids and keys are checked to be plain words, and the value is hex: no quoting.
    let mut line = format!(
        "add-generic-password -s {service} -a {key} -T {TOOL} -w {}",
        to_hex(value)
    );
    if let Some(chain) = chain {
        line.push_str(&format!(" \"{}\"", chain.display()));
    }
    line.push('\n');
    line
}

pub fn fetch(chain: Option<&Path>, service: &str, key: &str) -> Option<String> {
    let mut cmd = Command::new(TOOL);
    cmd.args(["find-generic-password", "-s", service, "-a", key, "-w"]);
    if let Some(chain) = chain {
        cmd.arg(chain);
    }
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    from_hex(&String::from_utf8_lossy(&out.stdout))
}

pub fn remove(chain: Option<&Path>, service: &str, key: &str) {
    let mut cmd = Command::new(TOOL);
    cmd.args(["delete-generic-password", "-s", service, "-a", key]);
    if let Some(chain) = chain {
        cmd.arg(chain);
    }
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against a real keychain created for the test and thrown away after. Ignored by
    /// default: `security create-keychain` adds to the user's search list for its duration.
    /// `cargo test -p fibo-platform keychain -- --ignored`
    #[test]
    #[ignore = "creates a real temporary keychain"]
    fn a_value_comes_back_from_a_real_keychain_exactly() {
        use std::path::PathBuf;

        /// Deletes the temporary keychain however the test ends.
        struct Temporary(PathBuf);
        impl Drop for Temporary {
            fn drop(&mut self) {
                let _ = Command::new(TOOL)
                    .arg("delete-keychain")
                    .arg(&self.0)
                    .status();
            }
        }
        let chain = std::env::temp_dir().join(format!("kl-secret-{}.keychain", std::process::id()));
        let run = |args: &[&str]| {
            assert!(
                Command::new(TOOL).args(args).status().unwrap().success(),
                "{args:?}"
            );
        };
        let name = chain.to_str().unwrap();
        run(&["create-keychain", "-p", "test", name]);
        let _temporary = Temporary(chain.clone());
        run(&["unlock-keychain", "-p", "test", name]);
        // Each one replaces the last: replacing must work without a dialog.
        for value in [
            "sk-abc",
            "带 空格 和 '引号' \"双引号\" $(rm -rf /)",
            "换\n行",
            "😀",
        ] {
            let at = std::time::Instant::now();
            store(Some(&chain), "mooring.plugin.p", "token", value).unwrap();
            assert!(
                at.elapsed() < std::time::Duration::from_secs(3),
                "a dialog?"
            );
            assert_eq!(
                fetch(Some(&chain), "mooring.plugin.p", "token").as_deref(),
                Some(value)
            );
        }
        remove(Some(&chain), "mooring.plugin.p", "token");
        assert_eq!(fetch(Some(&chain), "mooring.plugin.p", "token"), None);
    }

    #[test]
    fn hex_round_trips_whatever_is_in_it() {
        for value in ["", "a", "带 '引号'\n换行 😀"] {
            assert_eq!(from_hex(&to_hex(value)).as_deref(), Some(value));
        }
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
    }

    /// A real `security` reads the line, for an item that is not there: nothing is stored.
    #[test]
    fn a_line_up_to_the_limit_is_one_command_and_a_longer_secret_is_refused_first() {
        let asked = |len: usize| {
            let start = "find-generic-password -s fibo-test-no-such-item -a ";
            let line = format!("{start}{}\n", "6".repeat(len - start.len() - 1));
            let mut child = Command::new(TOOL)
                .arg("-i")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(line.as_bytes()).unwrap();
            drop(stdin);
            let out = child.wait_with_output().unwrap();
            String::from_utf8_lossy(&out.stderr).contains("unknown command")
        };
        assert!(!asked(LINE_MAX), "the limit itself is one command");
        assert!(asked(LINE_MAX + 1), "past it the rest is another command");

        // A keychain that does not exist: a store that got past the check could not succeed.
        let nowhere = Path::new("/nonexistent/fibo-test.keychain");
        let store = |len: usize| store(Some(nowhere), "fibo.test", "token", &"k".repeat(len));
        let Err(StoreError::TooLong { max }) = store(3000) else {
            panic!("a value that does not fit in one line must be refused");
        };
        assert!(matches!(store(max + 1), Err(StoreError::TooLong { .. })));
        assert!(!matches!(store(max), Err(StoreError::TooLong { .. })));
    }

    #[test]
    fn store_prompt_keeps_the_existing_address_and_hex_encodes_the_value() {
        let chain = Path::new("/test fixtures/custom login.keychain");
        assert_eq!(
            store_line(Some(chain), "mooring.plugin.p", "token", "a b\n"),
            "add-generic-password -s mooring.plugin.p -a token -T /usr/bin/security -w 6120620a \"/test fixtures/custom login.keychain\"\n"
        );
        assert_eq!(
            store_line(None, "mooring.plugin.p", "token", "42"),
            "add-generic-password -s mooring.plugin.p -a token -T /usr/bin/security -w 3432\n"
        );
    }
}
