//! What a phone and a machine run inside the tunnel, so the relay sees only ciphertext.
//!
//! Pairing hands the phone two 256-bit [`Code`]s (in the QR):
//! - the machine's code, shared by its phones: the routing token in the phone's URL is
//!   derived from it ([`Code::token`]), and the relay only ever holds the token's hash;
//! - the phone's own key: the pre-shared key of a `Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s`
//!   handshake ([`initiate`], [`respond`]). Nothing the relay sees reveals it, and each
//!   phone can be unpaired alone. Fresh ephemeral keys on every connection give each one
//!   its own keys (forward secrecy).
//!
//! The phone starts: its first WebSocket message is the handshake's first message, the
//! machine answers with the second, and every later message is one [`Channel::seal`]ed
//! plaintext: a kind byte, then its payload.
//! - [`DATA`]: the next bytes of the remote protocol's JSON lines, cut anywhere.
//! - [`ACK`]: a big-endian u32, how many DATA payload bytes the sender has taken in.
//!   A machine keeps at most [`WINDOW`] unacknowledged bytes in flight to one phone, so a
//!   phone that stops reading holds up only itself, whichever relay is between.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use sha2::{Digest, Sha256};
use std::io;
use std::sync::Arc;

pub const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"keepline remote 1";
pub const DATA: u8 = 0;
pub const ACK: u8 = 1;
/// Largest DATA payload in one message; a Noise message is at most 65535 bytes.
pub const CHUNK: usize = 32 * 1024;
/// Unacknowledged DATA bytes a machine sends one phone before waiting.
pub const WINDOW: u64 = 1 << 20;
const MAX_NOISE: usize = 65535;

#[derive(Clone, PartialEq, Eq)]
pub struct Code([u8; 32]);

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code(..)")
    }
}

impl Code {
    pub fn generate() -> io::Result<Self> {
        let mut code = [0; 32];
        getrandom::fill(&mut code).map_err(|e| io::Error::other(e.to_string()))?;
        Ok(Self(code))
    }
    pub fn parse(text: &str) -> Option<Self> {
        URL_SAFE_NO_PAD
            .decode(text.trim())
            .ok()?
            .try_into()
            .ok()
            .map(Self)
    }
    /// The code as the pairing link carries it.
    pub fn text(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0)
    }
    /// What the phone puts in `/c/<token>/…`.
    pub fn token(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.derive(b"keepline route 1"))
    }
    /// The Noise pre-shared key this code gives, when it is a device key.
    pub fn psk(&self) -> [u8; 32] {
        self.derive(b"keepline psk 1")
    }
    fn derive(&self, label: &[u8]) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(label);
        h.update([0]);
        h.update(self.0);
        h.finalize().into()
    }
    /// The 32 bytes behind the code.
    pub fn bytes(&self) -> [u8; 32] {
        self.0
    }
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    fn handshake(
        &self,
        initiator: bool,
        ephemeral: Option<&[u8; 32]>,
    ) -> io::Result<snow::HandshakeState> {
        let psk = self.psk();
        let mut b = snow::Builder::new(PATTERN.parse().map_err(noise)?)
            .prologue(PROLOGUE)
            .map_err(noise)?
            .psk(0, &psk)
            .map_err(noise)?;
        if let Some(e) = ephemeral {
            b = b.fixed_ephemeral_key_for_testing_only(e);
        }
        if initiator {
            b.build_initiator()
        } else {
            b.build_responder()
        }
        .map_err(noise)
    }
}

/// The phone's side, after sending the first message.
pub struct Handshake(snow::HandshakeState);

/// Starts a connection: send the returned bytes as the first WebSocket message.
pub fn initiate(key: &Code) -> io::Result<(Handshake, Vec<u8>)> {
    initiate_with(key, None)
}

/// [`initiate`] with a chosen ephemeral key: only for the test vectors.
#[doc(hidden)]
pub fn initiate_with(key: &Code, ephemeral: Option<&[u8; 32]>) -> io::Result<(Handshake, Vec<u8>)> {
    let mut hs = key.handshake(true, ephemeral)?;
    let mut first = vec![0; MAX_NOISE];
    let n = hs.write_message(&[], &mut first).map_err(noise)?;
    first.truncate(n);
    Ok((Handshake(hs), first))
}

impl Handshake {
    /// Takes the machine's answer; fails if it did not know the code.
    pub fn finish(mut self, answer: &[u8]) -> io::Result<Channel> {
        self.0
            .read_message(answer, &mut [0; MAX_NOISE])
            .map_err(noise)?;
        Ok(Channel(self.0.into_transport_mode().map_err(noise)?))
    }

    /// Takes the machine's answer and splits the session into independent send/receive halves.
    pub fn finish_split(mut self, answer: &[u8]) -> io::Result<(SendHalf, RecvHalf)> {
        self.0
            .read_message(answer, &mut [0; MAX_NOISE])
            .map_err(noise)?;
        let state = Arc::new(self.0.into_stateless_transport_mode().map_err(noise)?);
        Ok((
            SendHalf {
                state: Arc::clone(&state),
                nonce: 0,
            },
            RecvHalf { state, nonce: 0 },
        ))
    }
}

/// The machine's side: answers a phone's first message, failing unless it held `key`.
pub fn respond(key: &Code, first: &[u8]) -> io::Result<(Channel, Vec<u8>)> {
    respond_with(key, first, None)
}

/// The machine's side: answers a phone's first message and returns independent send/receive
/// halves so outbound sealing never contends with inbound decryption.
pub fn respond_split(key: &Code, first: &[u8]) -> io::Result<(SendHalf, RecvHalf, Vec<u8>)> {
    respond_split_with(key, first, None)
}

/// [`respond`] with a chosen ephemeral key: only for the test vectors.
#[doc(hidden)]
pub fn respond_with(
    key: &Code,
    first: &[u8],
    ephemeral: Option<&[u8; 32]>,
) -> io::Result<(Channel, Vec<u8>)> {
    let mut hs = key.handshake(false, ephemeral)?;
    hs.read_message(first, &mut [0; MAX_NOISE]).map_err(noise)?;
    let mut answer = vec![0; MAX_NOISE];
    let n = hs.write_message(&[], &mut answer).map_err(noise)?;
    answer.truncate(n);
    Ok((Channel(hs.into_transport_mode().map_err(noise)?), answer))
}

#[doc(hidden)]
pub fn respond_split_with(
    key: &Code,
    first: &[u8],
    ephemeral: Option<&[u8; 32]>,
) -> io::Result<(SendHalf, RecvHalf, Vec<u8>)> {
    let mut hs = key.handshake(false, ephemeral)?;
    hs.read_message(first, &mut [0; MAX_NOISE]).map_err(noise)?;
    let mut answer = vec![0; MAX_NOISE];
    let n = hs.write_message(&[], &mut answer).map_err(noise)?;
    answer.truncate(n);
    let state = Arc::new(hs.into_stateless_transport_mode().map_err(noise)?);
    Ok((
        SendHalf {
            state: Arc::clone(&state),
            nonce: 0,
        },
        RecvHalf { state, nonce: 0 },
        answer,
    ))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    Data(Vec<u8>),
    Ack(u32),
}

pub struct Channel(snow::TransportState);

/// Independent outbound half of a Noise transport session (`StatelessTransportState`).
pub struct SendHalf {
    state: Arc<snow::StatelessTransportState>,
    nonce: u64,
}

/// Independent inbound half of a Noise transport session (`StatelessTransportState`).
pub struct RecvHalf {
    state: Arc<snow::StatelessTransportState>,
    nonce: u64,
}

fn frame_plain(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(1 + payload.len());
    plain.push(kind);
    plain.extend_from_slice(payload);
    plain
}

fn parse_plain(plain: &[u8]) -> io::Result<Message> {
    match plain.split_first() {
        Some((&DATA, rest)) => Ok(Message::Data(rest.to_vec())),
        Some((&ACK, rest)) => rest
            .try_into()
            .map(|b| Message::Ack(u32::from_be_bytes(b)))
            .map_err(|_| io::Error::other("bad ack")),
        _ => Err(io::Error::other("unknown message kind")),
    }
}

impl Channel {
    pub fn data(&mut self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        if bytes.len() > CHUNK {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "DATA payload over CHUNK",
            ));
        }
        self.seal(DATA, bytes)
    }
    pub fn ack(&mut self, n: u32) -> io::Result<Vec<u8>> {
        self.seal(ACK, &n.to_be_bytes())
    }
    fn seal(&mut self, kind: u8, payload: &[u8]) -> io::Result<Vec<u8>> {
        let plain = frame_plain(kind, payload);
        let mut out = vec![0; plain.len() + 16];
        let n = self.0.write_message(&plain, &mut out).map_err(noise)?;
        out.truncate(n);
        Ok(out)
    }
    /// Fails on anything tampered with, replayed, reordered or of an unknown kind.
    pub fn open(&mut self, message: &[u8]) -> io::Result<Message> {
        if message.len() > MAX_NOISE {
            return Err(noise("message too large"));
        }
        let mut plain = vec![0; message.len()];
        let n = self.0.read_message(message, &mut plain).map_err(noise)?;
        plain.truncate(n);
        parse_plain(&plain)
    }
}

impl SendHalf {
    pub fn data(&mut self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        if bytes.len() > CHUNK {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "DATA payload over CHUNK",
            ));
        }
        self.seal(DATA, bytes)
    }
    pub fn ack(&mut self, n: u32) -> io::Result<Vec<u8>> {
        self.seal(ACK, &n.to_be_bytes())
    }
    fn seal(&mut self, kind: u8, payload: &[u8]) -> io::Result<Vec<u8>> {
        if self.nonce == u64::MAX {
            return Err(noise("send nonce exhausted"));
        }
        let plain = frame_plain(kind, payload);
        let mut out = vec![0; plain.len() + 16];
        let n = self
            .state
            .write_message(self.nonce, &plain, &mut out)
            .map_err(noise)?;
        self.nonce += 1;
        out.truncate(n);
        Ok(out)
    }
}

impl RecvHalf {
    /// Fails on anything tampered with, replayed, reordered or of an unknown kind.
    pub fn open(&mut self, message: &[u8]) -> io::Result<Message> {
        if self.nonce == u64::MAX {
            return Err(noise("recv nonce exhausted"));
        }
        if message.len() > MAX_NOISE {
            return Err(noise("message too large"));
        }
        let mut plain = vec![0; message.len()];
        let n = self
            .state
            .read_message(self.nonce, message, &mut plain)
            .map_err(noise)?;
        self.nonce += 1;
        plain.truncate(n);
        parse_plain(&plain)
    }
}

fn noise(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("noise: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(code: &Code) -> (Channel, Channel) {
        let (hs, first) = initiate(code).unwrap();
        let (machine, answer) = respond(code, &first).unwrap();
        (hs.finish(&answer).unwrap(), machine)
    }

    #[test]
    fn both_sides_talk_after_the_handshake() {
        let code = Code::generate().unwrap();
        let (mut phone, mut machine) = pair(&code);
        let m = phone.data(b"{\"id\":1}\n").unwrap();
        assert_eq!(
            machine.open(&m).unwrap(),
            Message::Data(b"{\"id\":1}\n".to_vec())
        );
        let m = machine.data(&[7; CHUNK]).unwrap();
        assert!(m.len() < MAX_NOISE);
        assert_eq!(phone.open(&m).unwrap(), Message::Data(vec![7; CHUNK]));
        let m = phone.ack(CHUNK as u32).unwrap();
        assert_eq!(machine.open(&m).unwrap(), Message::Ack(CHUNK as u32));
    }

    #[test]
    fn a_wrong_code_tampering_or_replay_fails() {
        let code = Code::generate().unwrap();
        let (hs, first) = initiate(&Code::generate().unwrap()).unwrap();
        assert!(respond(&code, &first).is_err());
        drop(hs);

        let (mut phone, mut machine) = pair(&code);
        let mut m = phone.data(b"hi").unwrap();
        let replay = m.clone();
        m[3] ^= 1;
        assert!(machine.open(&m).is_err());

        let (mut phone, mut machine) = pair(&code);
        let m = phone.data(b"hi").unwrap();
        machine.open(&m).unwrap();
        assert!(machine.open(&m).is_err());
        // A message from another connection with the same code does not open either.
        assert!(machine.open(&replay).is_err());
    }

    #[test]
    fn code_text_round_trips_and_derivations_differ() {
        let code = Code::generate().unwrap();
        assert_eq!(Code::parse(&code.text()), Some(code.clone()));
        assert_eq!(Code::parse("short"), None);
        let token = code.token();
        assert_eq!(token.len(), 43);
        assert_ne!(token, code.text());
        assert_ne!(code.psk().to_vec(), URL_SAFE_NO_PAD.decode(&token).unwrap());
        assert!(crate::wire::client_path(&format!("/c/{token}/keepline")).is_some());
        assert_eq!(format!("{code:?}"), "Code(..)");
    }

    #[test]
    fn split_halves_encrypt_and_decrypt_independently_and_reject_replay() {
        let code = Code::generate().unwrap();
        let (hs, first) = initiate(&code).unwrap();
        let (mut m_send, mut m_recv, answer) = respond_split(&code, &first).unwrap();
        let (mut p_send, mut p_recv) = hs.finish_split(&answer).unwrap();

        let t1 = std::thread::spawn(move || {
            let mut frames = Vec::new();
            for i in 0u32..32 {
                frames.push(m_send.data(&i.to_be_bytes()).unwrap());
            }
            frames
        });
        let t2 = std::thread::spawn(move || {
            let mut acks = Vec::new();
            for i in 0u32..32 {
                acks.push(p_send.ack(i).unwrap());
            }
            acks
        });
        let frames = t1.join().unwrap();
        let acks = t2.join().unwrap();

        for (i, frame) in frames.iter().enumerate() {
            assert_eq!(
                p_recv.open(frame).unwrap(),
                Message::Data((i as u32).to_be_bytes().to_vec())
            );
        }
        // Replaying any previously opened frame fails because the nonce moved on.
        assert!(p_recv.open(&frames[0]).is_err());
        for (i, ack) in acks.iter().enumerate() {
            assert_eq!(m_recv.open(ack).unwrap(), Message::Ack(i as u32));
        }
        assert!(m_recv.open(&acks[0]).is_err());
    }

    #[test]
    fn oversized_data_or_ciphertext_returns_error_instead_of_panicking() {
        let code = Code::generate().unwrap();
        let (mut phone, mut machine) = pair(&code);
        let too_big = vec![0u8; CHUNK + 1];
        assert_eq!(
            phone.data(&too_big).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(machine.open(&vec![0u8; MAX_NOISE + 1]).is_err());

        let (hs, first) = initiate(&code).unwrap();
        let (mut send, mut recv, answer) = respond_split(&code, &first).unwrap();
        let _ = hs.finish_split(&answer).unwrap();
        assert_eq!(
            send.data(&too_big).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert!(recv.open(&vec![0u8; MAX_NOISE + 1]).is_err());
    }
}
