//! Keep the original keychain address across independently updated hosts and windows.
use super::{StoreError, fetch, remove, store};
use std::path::PathBuf;

fn address(plugin: &str, chain: Option<std::ffi::OsString>) -> (Option<PathBuf>, String) {
    (chain.map(PathBuf::from), format!("mooring.plugin.{plugin}"))
}

/// An isolated run can select its own keychain instead of the login one.
fn configured(plugin: &str) -> (Option<PathBuf>, String) {
    address(plugin, std::env::var_os("MOORING_KEYCHAIN"))
}

pub fn set(plugin: &str, key: &str, value: &str) -> Result<(), StoreError> {
    let (chain, service) = configured(plugin);
    store(chain.as_deref(), &service, key, value)
}

pub fn get(plugin: &str, key: &str) -> Option<String> {
    let (chain, service) = configured(plugin);
    fetch(chain.as_deref(), &service, key)
}

pub fn delete(plugin: &str, key: &str) {
    let (chain, service) = configured(plugin);
    remove(chain.as_deref(), &service, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_address_keeps_the_same_service_in_an_isolated_keychain() {
        assert_eq!(
            address("example", None),
            (None, "mooring.plugin.example".into())
        );
        assert_eq!(
            address("example", Some("fixture dir/test.keychain".into())),
            (
                Some(PathBuf::from("fixture dir/test.keychain")),
                "mooring.plugin.example".into()
            )
        );
    }
}
