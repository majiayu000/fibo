//! Not asked for on this system yet.
use std::io;
use std::time::Duration;

pub const SUPPORTED: bool = false;

#[derive(Debug)]
pub enum Held {}

impl Held {
    pub fn new(_: &str, _: Duration) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn renew(&self, _: Duration) -> io::Result<()> {
        match *self {}
    }
}

pub fn on_external_power() -> bool {
    false
}
