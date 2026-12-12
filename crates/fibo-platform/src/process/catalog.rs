//! Fetch a plugin catalog, signature or file with the system's curl. Local
//! catalogs may use file URLs, but a redirect may only lead to HTTPS.
use std::process::{Command, Stdio};

#[derive(Debug)]
pub enum Error {
    Start(std::io::Error),
    Exit { code: Option<i32>, reason: String },
}

fn command(url: &str, max: u64) -> Command {
    // Keep the same PATH lookup and curl configuration as older hosts.
    let mut command = Command::new("curl");
    super::no_console(&mut command);
    command
        .args(["-fsSL", "--max-time", "20", "--max-filesize"])
        .arg(max.to_string())
        .args(["--proto", "=https,file", "--proto-redir", "=https", "--"])
        .arg(url)
        .stdin(Stdio::null());
    command
}

pub fn fetch(url: &str, max: u64) -> Result<Vec<u8>, Error> {
    let out = command(url, max).output().map_err(Error::Start)?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(Error::Exit {
            code: out.status.code(),
            reason: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_uses_only_the_named_url_and_bounded_https_redirects() {
        let request = command("-not-an-option/index.json", 123);
        let arguments: Vec<_> = request
            .get_args()
            .map(|arg| arg.to_str().unwrap())
            .collect();
        assert_eq!(request.get_program(), "curl");
        assert_eq!(
            arguments,
            [
                "-fsSL",
                "--max-time",
                "20",
                "--max-filesize",
                "123",
                "--proto",
                "=https,file",
                "--proto-redir",
                "=https",
                "--",
                "-not-an-option/index.json",
            ]
        );
    }
}
