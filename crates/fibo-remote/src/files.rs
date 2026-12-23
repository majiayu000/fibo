//! The reply to `file`: one file of a conversation's repository, for reading on a phone.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRead {
    /// Where the file really is, links followed.
    pub path: String,
    /// Empty for a picture.
    pub text: String,
    /// `text` is Markdown to be drawn; otherwise it is shown as it is written.
    pub markdown: bool,
    /// Only the start of the text.
    pub truncated: bool,
    /// A picture's bytes as base64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The picture's type, by its bytes: `image/png`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// The picture was too large for one line of the protocol; this is a smaller copy.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shrunk: bool,
}
