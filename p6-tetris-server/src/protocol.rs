use crate::game::Action;
use std::io;

pub fn valid_username(name: &str) -> bool {
    (1..=32).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_graphic())
}

pub fn action(field: &str) -> Option<u8> {
    match field.as_bytes() {
        &[byte] if Action::try_from(byte).is_ok() => Some(byte),
        _ => None,
    }
}

pub fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// Keep partial TCP lines between reads. An oversized or non-ASCII line
/// produces one invalid command when its newline finally arrives.
#[derive(Default)]
pub struct Lines {
    partial: Vec<u8>,
    invalid: bool,
}

impl Lines {
    pub fn feed(&mut self, bytes: &[u8], mut line: impl FnMut(&str)) {
        for &byte in bytes {
            if byte == b'\n' {
                let text = if self.invalid {
                    ""
                } else {
                    std::str::from_utf8(&self.partial).unwrap()
                };
                line(text);
                self.partial.clear();
                self.invalid = false;
            } else if !byte.is_ascii() || self.partial.len() >= 128 {
                self.invalid = true;
            } else if !self.invalid {
                self.partial.push(byte);
            }
        }
    }
}
