use hackflare_bench::monitor::{ResourceSample, parse_vm_rss_kb};

#[test]
fn sample_serialization_roundtrip() {
    let sample = ResourceSample {
        t: 0.0,
        cpu_percent: 12.5,
        ram_mb: 256.0,
    };
    let json = serde_json::to_string(&sample).expect("serialization failed");
    let back: ResourceSample = serde_json::from_str(&json).expect("deserialization failed");
    assert_eq!(sample.t, back.t);
    assert_eq!(sample.cpu_percent, back.cpu_percent);
    assert_eq!(sample.ram_mb, back.ram_mb);
}

#[test]
fn parse_vm_rss_kb_works() {
    let status = "Name: test\nVmRSS:   12345 kB\nVmSize: 99999 kB\n";
    assert_eq!(parse_vm_rss_kb(status), 12345);

    let status_no_rss = "Name: test\nVmSize: 99999 kB\n";
    assert_eq!(parse_vm_rss_kb(status_no_rss), 0);
}
