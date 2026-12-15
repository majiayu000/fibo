//! Clipboard attachments and files explicitly dropped on another computer's pane.
//! Only the paths the owning host acknowledges can go into the terminal.
use super::Pane;
use base64::Engine;
use fibo_core::protocol::{MAX_DROP_BYTES, Reply, Request};
use gpui::{Context, prelude::*};
use std::io::Read;
use std::path::PathBuf;

pub(super) enum Attachment {
    /// Off the clipboard.
    Bytes(Vec<u8>),
    /// A file here, dropped on the pane.
    File(PathBuf),
}

impl Pane {
    fn attachment_owner(&self) -> Option<String> {
        let state = self.connection.state.lock().ok()?;
        if state.dropped || state.ended {
            return None;
        }
        state.instance.clone()
    }

    /// Sends the attachments to this pane's host, then pastes their paths there; nothing is
    /// pasted when one of them can't go.
    pub(super) fn send_attachments(
        &mut self,
        attachments: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) {
        let socket = self.socket.clone();
        let Some(owner) = self.attachment_owner() else {
            self.local_error = Some(t!("无法确认这台电脑的身份，请重新连接").into());
            cx.notify();
            return;
        };
        self.local_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let instance = owner.clone();
            let sent = cx
                .background_spawn(async move {
                    (attachments.into_iter())
                        .map(|p| upload(&socket, &instance, p))
                        .collect::<Result<Vec<_>, String>>()
                })
                .await;
            this.update(cx, |pane, cx| match sent {
                Ok(paths) if pane.attachment_owner().as_ref() == Some(&owner) => {
                    pane.prefill(&crate::terminal::terminal_input::dropped_paths(&paths), cx);
                }
                Ok(_) => {
                    pane.local_error = Some(t!("后台连接已更换，请重新打开后再试").into());
                    cx.notify();
                }
                Err(e) => {
                    pane.local_error = Some(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }
}

fn request(attachment: Attachment) -> Result<Request, String> {
    let bytes = match attachment {
        Attachment::Bytes(bytes) => bytes,
        Attachment::File(path) => {
            let fail = |e| format!("{}: {e}", path.display());
            let meta = path.symlink_metadata().map_err(fail)?;
            if !meta.is_file() {
                return Err(t!("只能拖入普通文件，不能传目录、链接或设备").into());
            }
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .map_err(fail)?
                .take(MAX_DROP_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(fail)?;
            if bytes.len() > MAX_DROP_BYTES {
                return Err(t!("文件超过 11 MiB，传不到另一台电脑").into());
            }
            // "P1" and "BM" alone look like image headers, even in a CSV.
            // Convert only files named as pictures. Clipboard data has no name.
            if image::ImageFormat::from_path(&path).is_err() || image::guess_format(&bytes).is_err()
            {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .ok_or_else(|| t!("文件名无效，请改名后再拖入").to_owned())?;
                return Ok(Request::SaveFile {
                    name: name.to_owned(),
                    data: base64::engine::general_purpose::STANDARD.encode(&bytes),
                });
            }
            bytes
        }
    };
    let bytes = as_sent(bytes)?;
    if bytes.len() > MAX_DROP_BYTES {
        return Err(t!("图片超过 11 MB，传不到另一台电脑").into());
    }
    Ok(Request::SaveImage {
        data: base64::engine::general_purpose::STANDARD.encode(&bytes),
    })
}

fn upload(
    socket: &std::path::Path,
    instance: &str,
    attachment: Attachment,
) -> Result<PathBuf, String> {
    let request = request(attachment)?;
    match fibo_core::delivery::attempt_on(socket, instance, &request).into_result() {
        Ok(Reply::Text(path)) => Ok(PathBuf::from(path)),
        Ok(other) => Err(format!("unexpected reply: {other:?}")),
        Err(e) => Err(refusal(
            &e.to_string(),
            matches!(request, Request::SaveFile { .. }),
        )),
    }
}

fn refusal(error: &str, file: bool) -> String {
    if !error.starts_with("unsupported or invalid request") {
        return error.to_owned();
    }
    if file {
        t!("那台电脑上的 Fibo 还收不了普通文件，请先更新").into()
    } else {
        t!("那台电脑上的 Fibo 太旧，还收不了图片；更新它之后再试").into()
    }
}

/// PNG, JPEG, GIF and WebP go as they are (the host keeps only those); another picture,
/// such as the TIFF some apps copy, goes as PNG. Anything else isn't sent.
fn as_sent(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    use image::ImageFormat as F;
    let not_a_picture = || t!("无法读取这张图片").to_owned();
    match image::guess_format(&bytes) {
        Ok(F::Png | F::Jpeg | F::Gif | F::WebP) => Ok(bytes),
        Ok(_) => {
            let decoded = image::load_from_memory(&bytes).map_err(|_| not_a_picture())?;
            let mut png = std::io::Cursor::new(Vec::new());
            decoded
                .write_to(&mut png, F::Png)
                .map_err(|e| e.to_string())?;
            Ok(png.into_inner())
        }
        Err(_) => Err(not_a_picture()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_the_host_keeps_go_as_they_are_and_others_as_png() {
        let png = b"\x89PNG\r\n\x1a\n rest".to_vec();
        assert_eq!(as_sent(png.clone()).unwrap(), png);
        let mut tiff = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(2, 2)
            .write_to(&mut tiff, image::ImageFormat::Tiff)
            .unwrap();
        let sent = as_sent(tiff.into_inner()).unwrap();
        assert!(sent.starts_with(b"\x89PNG"));
        assert!(as_sent(b"%PDF-1.7".to_vec()).is_err());
        assert!(as_sent(b"fn main() {}".to_vec()).is_err());
    }

    #[test]
    fn a_replaced_forward_gets_no_file_bytes() {
        use fibo_core::protocol::{CONTROL, MAJOR, receive, send};
        let dir = std::env::temp_dir().join(format!("fb-up-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let file = dir.join("notes.txt");
        std::fs::write(&file, "notes").unwrap();
        let socket = dir.join("s");
        let listener = fibo_platform::local::Listener::bind(&socket).unwrap();
        let peer = std::thread::spawn(move || {
            let mut stream = listener.accept().unwrap();
            assert!(matches!(
                receive(&mut stream).unwrap(),
                Request::Hello { .. }
            ));
            let hello = Reply::Hello {
                major: MAJOR,
                instance: "replacement".into(),
                build: Default::default(),
            };
            send(&mut stream, CONTROL, &hello).unwrap();
            assert!(receive::<Request>(&mut stream).is_err());
        });
        let result = upload(&socket, "original", Attachment::File(file));
        peer.join().unwrap();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.is_err());
    }

    #[test]
    fn a_csv_header_that_looks_like_an_image_stays_a_file() {
        let path = std::env::temp_dir().join(format!("fb-columns-{}.csv", std::process::id()));
        let bytes = b"P1,P2,P3\n1,2,3\n";
        std::fs::write(&path, bytes).unwrap();
        let result = request(Attachment::File(path.clone()));
        std::fs::remove_file(&path).unwrap();
        let Request::SaveFile { name, data } = result.unwrap() else {
            panic!("CSV was sent as an image")
        };
        assert_eq!(name, path.file_name().unwrap().to_str().unwrap());
        assert_eq!(
            data,
            base64::engine::general_purpose::STANDARD.encode(bytes)
        );
    }

    #[test]
    fn ordinary_drops_send_only_the_basename_and_exact_bytes() {
        let root = std::env::temp_dir().join(format!("fb-drop-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let filename = "report ($1) 42.pdf";
        let path = root.join(filename);
        let bytes = b"%PDF-1.7\0\xff\n";
        std::fs::write(&path, bytes).unwrap();
        let Request::SaveFile { name, data } = request(Attachment::File(path.clone())).unwrap()
        else {
            panic!("ordinary file was sent as a picture")
        };
        assert_eq!(name, filename);
        assert_eq!(
            base64::engine::general_purpose::STANDARD
                .decode(data)
                .unwrap(),
            bytes
        );
        assert!(request(Attachment::Bytes(bytes.to_vec())).is_err());
        assert!(request(Attachment::File(root.clone())).is_err());
        #[cfg(unix)]
        {
            let link = root.join("link");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(request(Attachment::File(link)).is_err());
        }
        std::fs::File::create(&path)
            .unwrap()
            .set_len(MAX_DROP_BYTES as u64 + 1)
            .unwrap();
        assert!(request(Attachment::File(path)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_old_host_is_named_as_too_old() {
        assert_ne!(
            refusal(
                "unsupported or invalid request: unknown variant `SaveImage`",
                false
            ),
            "unsupported or invalid request: unknown variant `SaveImage`"
        );
        assert_ne!(
            refusal("unsupported or invalid request", true),
            refusal("unsupported or invalid request", false)
        );
        assert_eq!(refusal("disk full", true), "disk full");
    }
}
