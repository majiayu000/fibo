use super::StoreError;
use std::path::Path;

pub const AVAILABLE: bool = false;

pub fn store(_: Option<&Path>, _: &str, _: &str, _: &str) -> Result<(), StoreError> {
    Err(StoreError::Unsupported)
}

pub fn fetch(_: Option<&Path>, _: &str, _: &str) -> Option<String> {
    None
}

pub fn remove(_: Option<&Path>, _: &str, _: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_platform_without_a_keychain_cannot_store_or_read_a_value() {
        assert!(matches!(
            store(None, "mooring.plugin.p", "token", "v"),
            Err(StoreError::Unsupported)
        ));
        assert_eq!(fetch(None, "mooring.plugin.p", "token"), None);
    }
}
