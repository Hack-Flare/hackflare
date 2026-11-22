use hackflare_bench::dns::{FLAG_AA, build_query, parse_response, percentile};

#[test]
fn build_and_parse_roundtrip() {
    let query = build_query(42, "www.example.com", 1);
    // The response is fabricated: id=42, flags with AA set, rcode NOERROR,
    // one answer.
    let flags: u16 = 0x8000 | FLAG_AA | 0x0100; // QR+AA+RD
    let mut response = Vec::with_capacity(12 + query.len());
    response.extend_from_slice(&42u16.to_be_bytes());
    response.extend_from_slice(&flags.to_be_bytes());
    response.extend_from_slice(&1u16.to_be_bytes()); // qdcount
    response.extend_from_slice(&1u16.to_be_bytes()); // ancount
    response.extend_from_slice(&0u16.to_be_bytes());
    response.extend_from_slice(&0u16.to_be_bytes());
    response.extend_from_slice(&query[12..]); // copy the question section

    let parsed = parse_response(&response).expect("valid response");
    assert_eq!(parsed.id, 42);
    assert!(parsed.aa, "expected authoritative answer (cache hit)");
    assert_eq!(parsed.rcode, 0);
    assert_eq!(parsed.ancount, 1);

    // Non-authoritative response => cache miss.
    let flags_no_aa: u16 = 0x8000 | 0x0100;
    let mut response2 = Vec::new();
    response2.extend_from_slice(&43u16.to_be_bytes());
    response2.extend_from_slice(&flags_no_aa.to_be_bytes());
    response2.extend_from_slice(&1u16.to_be_bytes());
    response2.extend_from_slice(&0u16.to_be_bytes());
    response2.extend_from_slice(&0u16.to_be_bytes());
    response2.extend_from_slice(&0u16.to_be_bytes());
    response2.extend_from_slice(&query[12..]);
    let parsed2 = parse_response(&response2).expect("valid response");
    assert!(
        !parsed2.aa,
        "expected non-authoritative answer (cache miss)"
    );
}

#[test]
fn percentile_edges() {
    let empty: Vec<f64> = Vec::new();
    assert_eq!(percentile(&empty, 50.0), 0.0);
    let sorted = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    assert_eq!(percentile(&sorted, 50.0), 3.0);
    assert_eq!(percentile(&sorted, 100.0), 5.0);
}
