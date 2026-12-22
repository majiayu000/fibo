//! A plugin setting too sensitive for a file (`"secret": true`), kept in the login keychain.
use fibo_platform::keychain::{self, StoreError};

/// Only macOS has the keychain this goes through. Elsewhere a secret reads as unset (#509).
pub const SUPPORTED: bool = keychain::AVAILABLE;

fn store_error(error: StoreError) -> String {
    match error {
        StoreError::Unsupported => {
            t!("这台电脑上还不能保存密钥：目前只支持 macOS 钥匙串").to_owned()
        }
        StoreError::Start(e) => t!("运行 security 失败：{e}", e),
        StoreError::Write(e) => t!("写不进钥匙串：{e}", e),
        StoreError::Rejected(said) => {
            t!("写不进钥匙串：{e}", e = crate::content::short(&said, 200))
        }
        StoreError::TooLong { max } => t!("密钥太长：这里最多存 {max} 字节，原来的值没有改动", max),
    }
}

/// Tests of everything above this module use a table: they must not touch a real keychain.
#[cfg(test)]
mod fake {
    use std::collections::HashMap;
    use std::sync::Mutex;
    pub static TABLE: Mutex<Option<HashMap<(String, String), String>>> = Mutex::new(None);
    pub fn with<R>(f: impl FnOnce(&mut HashMap<(String, String), String>) -> R) -> R {
        let mut table = TABLE.lock().unwrap_or_else(|e| e.into_inner());
        f(table.get_or_insert_with(HashMap::new))
    }
}

pub fn set(plugin: &str, key: &str, value: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        fake::with(|t| t.insert((plugin.to_owned(), key.to_owned()), value.to_owned()));
        Ok(())
    }
    #[cfg(not(test))]
    keychain::plugin::set(plugin, key, value).map_err(store_error)
}
pub fn get(plugin: &str, key: &str) -> Option<String> {
    #[cfg(test)]
    {
        fake::with(|t| t.get(&(plugin.to_owned(), key.to_owned())).cloned())
    }
    #[cfg(not(test))]
    keychain::plugin::get(plugin, key)
}
pub fn delete(plugin: &str, key: &str) {
    #[cfg(test)]
    fake::with(|t| {
        t.remove(&(plugin.to_owned(), key.to_owned()));
    });
    #[cfg(not(test))]
    keychain::plugin::delete(plugin, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_secret_storage_has_a_localized_message() {
        assert_eq!(
            store_error(StoreError::Unsupported),
            t!("这台电脑上还不能保存密钥：目前只支持 macOS 钥匙串")
        );
    }
}
