// "Send my login to my Quest": RustyTube on a PC passes its login to RustyTube on a
// Meta Quest over your home network, because Google doesn't allow signing in inside apps.
//
// 1. The Quest waits for a connection (TCP port 47812) and shows its address.
// 2. You type that address into RustyTube on the PC, which connects.
// 3. Both make a one-time key together (X25519), so nobody listening on the network can
//    read what follows. Both show a 6-digit number made from that key: if the numbers
//    match, nobody is in the middle.
// 4. You confirm on the PC; it sends the login, encrypted (ChaCha20-Poly1305).
//
// The login never leaves your home network and is never sent anywhere else.

use ring::{aead, agreement, digest, rand};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

pub const PORT: u16 = 47812;
const HELLO: &[u8; 8] = b"RTLINK1\n";

/// What the PC sends.
#[derive(Serialize, Deserialize, Clone)]
pub struct Login {
    pub cookies: String, // the login file (Netscape cookies.txt)
    pub name: String,
    pub handle: String,
    pub photo: String,
}

/// News from a transfer in progress (the window shows it).
pub enum Event {
    /// The two devices are connected: check this number on both screens.
    Code(String),
    /// Quest: the login arrived. PC: it was sent.
    Done(Option<Login>),
    Failed(String),
}

/// This device's address on the home network ("192.168.1.23"), found without sending anything.
pub fn local_ip() -> Option<String> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("8.8.8.8:80").ok()?; // picks the network route; no packet is sent
    Some(s.local_addr().ok()?.ip().to_string())
}

struct Secure {
    key: aead::LessSafeKey,
    code: String,
}

/// Both sides: swap public keys and work out the shared key and the number to compare.
fn handshake(s: &mut TcpStream, quest_side: bool) -> Result<Secure, String> {
    let rng = rand::SystemRandom::new();
    let mine = agreement::EphemeralPrivateKey::generate(&agreement::X25519, &rng).map_err(|_| "no random numbers")?;
    let my_pub = mine.compute_public_key().map_err(|_| "key error")?;
    s.write_all(HELLO).and_then(|_| s.write_all(my_pub.as_ref())).map_err(|e| e.to_string())?;
    let mut hello = [0u8; 8];
    let mut theirs = [0u8; 32];
    s.read_exact(&mut hello).and_then(|_| s.read_exact(&mut theirs)).map_err(|e| e.to_string())?;
    if &hello != HELLO {
        return Err("That isn't RustyTube (or it's a different version).".into());
    }
    let (quest_pub, pc_pub) = if quest_side { (my_pub.as_ref().to_vec(), theirs.to_vec()) } else { (theirs.to_vec(), my_pub.as_ref().to_vec()) };
    let peer = agreement::UnparsedPublicKey::new(&agreement::X25519, theirs);
    let secret = agreement::agree_ephemeral(mine, &peer, |shared| {
        let mut ctx = digest::Context::new(&digest::SHA256);
        ctx.update(b"rustytube-link-v1");
        ctx.update(shared);
        ctx.update(&quest_pub);
        ctx.update(&pc_pub);
        ctx.finish()
    })
    .map_err(|_| "key error")?;
    let code_hash = digest::digest(&digest::SHA256, &[b"code".as_slice(), secret.as_ref()].concat());
    let n = u32::from_be_bytes(code_hash.as_ref()[..4].try_into().unwrap()) % 1_000_000;
    let code = format!("{:03} {:03}", n / 1000, n % 1000);
    let key = aead::UnboundKey::new(&aead::CHACHA20_POLY1305, secret.as_ref()).map_err(|_| "key error")?;
    Ok(Secure { key: aead::LessSafeKey::new(key), code })
}

/// The Quest: wait for a PC (until `stop` says so or a login arrives).
pub fn receive(events: Sender<Event>, stop: Receiver<()>) {
    let listener = match TcpListener::bind(("0.0.0.0", PORT)) {
        Ok(l) => l,
        Err(e) => {
            let _ = events.send(Event::Failed(format!("Couldn't wait for your PC: {e}")));
            return;
        }
    };
    let _ = listener.set_nonblocking(true);
    loop {
        if stop.try_recv().is_ok() {
            return;
        }
        match listener.accept() {
            Ok((mut s, from)) => {
                let _ = s.set_nonblocking(false);
                let _ = s.set_read_timeout(Some(Duration::from_secs(180))); // time to compare the numbers
                eprintln!("link: PC connected from {from}");
                match receive_one(&mut s, &events) {
                    Ok(login) => {
                        let _ = events.send(Event::Done(Some(login)));
                        return;
                    }
                    Err(e) => {
                        let _ = events.send(Event::Failed(e)); // keep waiting: you can try again
                    }
                }
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

fn receive_one(s: &mut TcpStream, events: &Sender<Event>) -> Result<Login, String> {
    let sec = handshake(s, true)?;
    let _ = events.send(Event::Code(sec.code.clone()));
    let mut len = [0u8; 4];
    s.read_exact(&mut len).map_err(|_| "Your PC stopped (or you pressed Cancel there).".to_string())?;
    let len = u32::from_be_bytes(len) as usize;
    if len > 1_000_000 {
        return Err("Too much data.".into());
    }
    let mut data = vec![0u8; len];
    s.read_exact(&mut data).map_err(|e| e.to_string())?;
    let plain = sec
        .key
        .open_in_place(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::empty(), &mut data)
        .map_err(|_| "The login couldn't be unlocked.".to_string())?;
    let login: Login = serde_json::from_slice(plain).map_err(|e| e.to_string())?;
    let _ = s.write_all(b"OK");
    Ok(login)
}

/// The PC: a connection that has shown its number and waits for you to confirm.
pub struct Sending {
    stream: TcpStream,
    sec: Secure,
}

impl Sending {
    pub fn code(&self) -> &str {
        &self.sec.code
    }
}

/// The PC: connect to the Quest's address ("192.168.1.23" or "192.168.1.23:47812").
pub fn connect(addr: &str) -> Result<Sending, String> {
    let addr = addr.trim();
    let with_port = if addr.contains(':') { addr.to_string() } else { format!("{addr}:{PORT}") };
    let sa: SocketAddr = with_port.parse().map_err(|_| "That doesn't look like the address your Quest shows (like 192.168.1.23).".to_string())?;
    let mut stream = TcpStream::connect_timeout(&sa, Duration::from_secs(8))
        .map_err(|e| format!("Couldn't reach your Quest ({e}). Is RustyTube's sign-in window open there, on the same Wi-Fi?"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(20)));
    let sec = handshake(&mut stream, false)?;
    Ok(Sending { stream, sec })
}

/// The PC: the numbers matched, send the login.
pub fn send(mut c: Sending, login: &Login) -> Result<(), String> {
    let mut data = serde_json::to_vec(login).map_err(|e| e.to_string())?;
    c.sec
        .key
        .seal_in_place_append_tag(aead::Nonce::assume_unique_for_key([0; 12]), aead::Aad::empty(), &mut data)
        .map_err(|_| "Couldn't lock the login.".to_string())?;
    c.stream.write_all(&(data.len() as u32).to_be_bytes()).and_then(|_| c.stream.write_all(&data)).map_err(|e| e.to_string())?;
    let mut ok = [0u8; 2];
    c.stream.read_exact(&mut ok).map_err(|_| "Your Quest didn't confirm it got the login.".to_string())?;
    Ok(())
}

/// Start waiting on the Quest in the background.
pub fn start_receiving() -> (Receiver<Event>, Sender<()>) {
    let (etx, erx) = channel();
    let (stx, srx) = channel();
    std::thread::spawn(move || receive(etx, srx));
    (erx, stx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_gets_from_the_pc_to_the_quest() {
        let (events, _stop) = start_receiving();
        std::thread::sleep(Duration::from_millis(300));
        let c = connect("127.0.0.1").expect("connects");
        let pc_code = c.code().to_string();
        let quest_code = match events.recv_timeout(Duration::from_secs(5)) {
            Ok(Event::Code(code)) => code,
            _ => panic!("the Quest should show a number"),
        };
        assert_eq!(pc_code, quest_code, "both screens show the same number");
        assert_eq!(pc_code.len(), 7); // "123 456"
        let login = Login { cookies: "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t0\tSID\tabc\n".into(), name: "Test".into(), handle: "@test".into(), photo: String::new() };
        send(c, &login).expect("sends");
        match events.recv_timeout(Duration::from_secs(5)) {
            Ok(Event::Done(Some(got))) => {
                assert_eq!(got.cookies, login.cookies);
                assert_eq!(got.handle, "@test");
            }
            _ => panic!("the Quest should get the login"),
        }
    }

    #[test]
    fn something_else_is_refused() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n not rustytube at all, padding padding");
        });
        assert!(connect(&format!("127.0.0.1:{port}")).is_err());
    }
}
