//! The native protocol through the relay, compressed as `ssh -o Compression=yes` compresses
//! it: a workspace is JSON and goes whole on each change (2 MB is usual), and a relay's
//! bandwidth is what a cloud server gives. One zstd stream each way for the session's
//! life, flushed after every piece so the other side can act on it at once; its window
//! holds the last workspace, so the next one mostly refers back to it.
use std::io;
use zstd::stream::raw::{CParameter, Decoder, Encoder, InBuffer, Operation, OutBuffer};

/// Large enough for one workspace and the next.
const WINDOW_LOG: u32 = 23;
/// Hard ceiling on uncompressed bytes produced by one `Unsqueeze::unpack` call (32 MiB:
/// well above `fibo_core::protocol::MAX_FRAME` = 16 MiB and `fibo_remote::protocol::MAX_LINE`
/// = 1 MiB so legitimate snapshots never truncate, while blocking zstd decompression bombs).
pub(super) const MAX_UNPACK_BYTES: usize = 32 * 1024 * 1024;

pub(super) struct Squeeze {
    encoder: Encoder<'static>,
    chunk: Vec<u8>,
}

impl Squeeze {
    pub(super) fn new() -> io::Result<Self> {
        let mut encoder = Encoder::new(3)?;
        encoder.set_parameter(CParameter::WindowLog(WINDOW_LOG))?;
        let chunk = vec![0; zstd::zstd_safe::CCtx::out_size().max(4096)];
        Ok(Self { encoder, chunk })
    }
    /// `bytes` compressed and flushed: everything the other side needs to decode them.
    pub(super) fn pack(&mut self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(bytes.len() / 2 + 64);
        let mut input = InBuffer::around(bytes);
        while input.pos() < bytes.len() {
            let mut o = OutBuffer::around(&mut self.chunk[..]);
            self.encoder.run(&mut input, &mut o)?;
            let n = o.pos();
            out.extend_from_slice(&self.chunk[..n]);
        }
        loop {
            let mut o = OutBuffer::around(&mut self.chunk[..]);
            let left = self.encoder.flush(&mut o)?;
            let n = o.pos();
            out.extend_from_slice(&self.chunk[..n]);
            if left == 0 {
                return Ok(out);
            }
        }
    }
}

pub(super) struct Unsqueeze {
    decoder: Decoder<'static>,
    chunk: Vec<u8>,
}

impl Unsqueeze {
    pub(super) fn new() -> io::Result<Self> {
        let mut decoder = Decoder::new()?;
        decoder.set_parameter(zstd::stream::raw::DParameter::WindowLogMax(WINDOW_LOG))?;
        let chunk = vec![0; zstd::zstd_safe::DCtx::out_size().max(4096)];
        Ok(Self { decoder, chunk })
    }
    /// What `packed` decodes to; a piece the other side flushed decodes whole.
    pub(super) fn unpack(&mut self, packed: &[u8]) -> io::Result<Vec<u8>> {
        self.unpack_limited(packed, MAX_UNPACK_BYTES)
    }

    fn unpack_limited(&mut self, packed: &[u8], limit: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(packed.len().saturating_mul(4).min(limit));
        let mut input = InBuffer::around(packed);
        loop {
            let prev_in = input.pos();
            let mut o = OutBuffer::around(&mut self.chunk[..]);
            self.decoder.run(&mut input, &mut o)?;
            let n = o.pos();
            if out.len().saturating_add(n) > limit {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "compressed payload exceeded maximum unpacked size",
                ));
            }
            out.extend_from_slice(&self.chunk[..n]);
            // Done once every byte went in and the last pass did not fill its buffer.
            if input.pos() == packed.len() && n < self.chunk.len() {
                return Ok(out);
            }
            if input.pos() == prev_in && n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "zstd decoder made no progress",
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_piece_decodes_as_it_arrives_and_a_repeat_costs_little() {
        let (mut s, mut u) = (Squeeze::new().unwrap(), Unsqueeze::new().unwrap());
        let workspace: Vec<u8> = (0..300_000)
            .flat_map(|i: u32| format!("{{\"id\":{i},\"t\":\"x{}\"}}", i % 97).into_bytes())
            .collect();
        let first = s.pack(&workspace).unwrap();
        assert_eq!(u.unpack(&first).unwrap(), workspace);
        // The next workspace, one field changed: within the window it refers back.
        let mut next = workspace.clone();
        next[100] = b'9';
        let second = s.pack(&next).unwrap();
        assert!(
            second.len() * 20 < first.len(),
            "{} vs {}",
            second.len(),
            first.len()
        );
        assert_eq!(u.unpack(&second).unwrap(), next);
        // Small pieces, one at a time, as a terminal sends them.
        for piece in [&b"a"[..], b"", b"hello"] {
            assert_eq!(u.unpack(&s.pack(piece).unwrap()).unwrap(), piece);
        }
    }

    #[test]
    fn zstd_bomb_is_rejected_without_allocating_past_limit() {
        // 40 MiB of zeroes compresses down to a few kilobytes (fits in a single Noise chunk).
        let bomb_raw = vec![0u8; MAX_UNPACK_BYTES + (8 << 20)];
        let mut s = Squeeze::new().unwrap();
        let bomb = s.pack(&bomb_raw).unwrap();
        assert!(
            bomb.len() < fibo_remote::secure::CHUNK,
            "expected high-ratio bomb under one Noise chunk, got {} bytes",
            bomb.len()
        );
        let mut u = Unsqueeze::new().unwrap();
        let err = u.unpack(&bomb).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn unpack_allows_payload_at_exact_limit_and_rejects_one_byte_over() {
        let mut s = Squeeze::new().unwrap();
        let exact = s.pack(&vec![b'a'; 1024]).unwrap();
        let mut u = Unsqueeze::new().unwrap();
        assert_eq!(u.unpack_limited(&exact, 1024).unwrap().len(), 1024);

        let mut s2 = Squeeze::new().unwrap();
        let over = s2.pack(&vec![b'a'; 1025]).unwrap();
        let mut u2 = Unsqueeze::new().unwrap();
        assert_eq!(
            u2.unpack_limited(&over, 1024).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
