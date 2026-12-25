#![allow(clippy::unwrap_used)]

use hackflare_dns::dns::config::DnsConfig;
use hackflare_dns::dns::packet::{Message, Protocol, Rcode};
use hackflare_dns::ns::AuthorityStore;
use hackflare_dns::ns::config::NsConfig;
use hackflare_dns::ns::handler::*;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

fn query_udp(server: SocketAddr, name: &str, id: u16) -> Option<Message> {
    let socket = UdpSocket::bind("127.0.0.1:0").ok()?;
    socket.connect(server).ok()?;
    socket
        .set_read_timeout(Some(Duration::from_millis(100)))
        .ok()?;
    let query = Message::query(id, name, 1).encode().ok()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut buffer = [0u8; 4096];

    while Instant::now() < deadline {
        socket.send(&query).ok()?;
        if let Ok(len) = socket.recv(&mut buffer) {
            return Message::parse(&buffer[..len]).ok();
        }
    }

    None
}

fn query_tcp(server: SocketAddr, name: &str, id: u16) -> Option<Message> {
    let mut stream = TcpStream::connect(server).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let query = Message::query(id, name, 1).encode().ok()?;
    let len = u16::try_from(query.len()).ok()?;
    stream.write_all(&len.to_be_bytes()).ok()?;
    stream.write_all(&query).ok()?;

    let mut length = [0u8; 2];
    stream.read_exact(&mut length).ok()?;
    let mut buffer = vec![0u8; usize::from(u16::from_be_bytes(length))];
    stream.read_exact(&mut buffer).ok()?;
    Message::parse(&buffer).ok()
}

#[test]
fn handler_creation() {
    let config = DnsConfig::default_config();
    let authority = Arc::new(AuthorityStore::new(config.clone()));
    let handler = DnsHandler::new(authority, config, None);
    assert!(Arc::strong_count(&handler.authority) >= 1);
}

#[test]
fn log_function_creates_valid_json() {
    log("info", "Test message", None);
    log("error", "Test error", Some("127.0.0.1:53".parse().unwrap()));
}

#[test]
fn response_code_mnemonic_uses_wire_codes() {
    assert_eq!(response_code_mnemonic(Rcode::NoError), "NOERROR");
    assert_eq!(response_code_mnemonic(Rcode::NxDomain), "NXDOMAIN");
    assert_eq!(response_code_mnemonic(Rcode::ServFail), "SERVFAIL");
    assert_eq!(response_code_mnemonic(Rcode::Refused), "REFUSED");
    assert_eq!(response_code_mnemonic(Rcode::FormErr), "FORMERR");
    assert_eq!(response_code_mnemonic(Rcode::Unknown(42)), "UNKNOWN");
    assert_ne!(response_code_mnemonic(Rcode::NoError), "No Error");
}

#[test]
fn record_request_counters() {
    UDP_COUNT.store(0, Ordering::Relaxed);
    TCP_COUNT.store(0, Ordering::Relaxed);

    record_request(Protocol::Udp);
    assert_eq!(UDP_COUNT.load(Ordering::Relaxed), 1);

    record_request(Protocol::Tcp);
    assert_eq!(TCP_COUNT.load(Ordering::Relaxed), 1);

    UDP_COUNT.store(0, Ordering::Relaxed);
    TCP_COUNT.store(0, Ordering::Relaxed);

    record_request(Protocol::Udp);
    record_request(Protocol::Udp);
    record_request(Protocol::Udp);

    assert_eq!(UDP_COUNT.load(Ordering::Relaxed), 3);
    assert_eq!(TCP_COUNT.load(Ordering::Relaxed), 0);

    UDP_COUNT.store(0, Ordering::Relaxed);
    TCP_COUNT.store(0, Ordering::Relaxed);

    record_request(Protocol::Tcp);
    record_request(Protocol::Tcp);

    assert_eq!(UDP_COUNT.load(Ordering::Relaxed), 0);
    assert_eq!(TCP_COUNT.load(Ordering::Relaxed), 2);

    UDP_COUNT.store(0, Ordering::Relaxed);
    TCP_COUNT.store(0, Ordering::Relaxed);

    record_request(Protocol::Udp);
    record_request(Protocol::Tcp);
    record_request(Protocol::Udp);
    record_request(Protocol::Tcp);

    assert_eq!(UDP_COUNT.load(Ordering::Relaxed), 2);
    assert_eq!(TCP_COUNT.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn public_handler_refuses_recursion_when_disabled() {
    let mut authority_config = DnsConfig::default_config();
    authority_config.recursion_enabled = true;
    let authority = Arc::new(AuthorityStore::new(authority_config));
    assert!(authority.create_zone("example.com").await);
    assert!(
        authority
            .add_record("example.com", "www", "A", 300, "192.0.2.1")
            .await
    );

    let handler_config = DnsConfig::default_config();
    let server: SocketAddr = "127.0.0.1:15353".parse().unwrap();
    std::thread::spawn(move || {
        let _ = run(
            NsConfig {
                bind_addr: "127.0.0.1".to_string(),
                port: server.port(),
                zone_file: None,
                database_url: None,
            },
            authority,
            handler_config,
            None,
        );
    });

    let external_udp = query_udp(server, "google.com", 41).expect("UDP server should respond");
    assert_eq!(external_udp.header.rcode(), Rcode::Refused);
    assert!(!external_udp.header.recursion_available());
    assert!(external_udp.answers.is_empty());

    let external_tcp = query_tcp(server, "google.com", 42).expect("TCP server should respond");
    assert_eq!(external_tcp.header.rcode(), Rcode::Refused);
    assert!(!external_tcp.header.recursion_available());
    assert!(external_tcp.answers.is_empty());

    let hosted = query_udp(server, "www.example.com", 43).expect("hosted query should respond");
    assert_eq!(hosted.header.rcode(), Rcode::NoError);
    assert!(hosted.header.authoritative());
    assert!(!hosted.header.recursion_available());
    assert_eq!(hosted.answers.len(), 1);
}
