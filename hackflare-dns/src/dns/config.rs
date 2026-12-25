use std::env;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::Duration;

/// Configuration for the DNS engine and recursive resolver.
/// All environment variables are loaded once at startup with sensible defaults.
#[derive(Debug, Clone)]
pub struct DnsConfig {
    /// Enable recursive resolution (default: false)
    pub recursion_enabled: bool,

    /// SOA record fields (defaults suitable for a secondary nameserver)
    /// SOA MNAME (primary nameserver) — default: `"ns1.hackflare.net."`
    pub soa_mname: String,
    /// SOA RNAME (responsible person) — default: `"dns.hackflare.net."`
    pub soa_rname: String,
    /// SOA refresh interval (seconds) — default: 3600
    pub soa_refresh: u32,
    /// SOA retry interval (seconds) — default: 600
    pub soa_retry: u32,
    /// SOA expire interval (seconds) — default: 604800 (7 days)
    pub soa_expire: u32,
    /// SOA minimum TTL / negative-caching TTL (RFC 2308) — default: 3600
    pub soa_minimum: u32,
    /// SOA record TTL (seconds) — default: 3600
    pub soa_ttl: u32,

    /// Authoritative nameservers advertised at the apex of every hosted zone
    /// (default: `["ns1.hackflare.net.", "ns2.hackflare.net."]`)
    pub nameservers: Vec<String>,

    /// UDP/Recursive resolver settings
    /// UDP attempts per upstream server — default: 4
    pub udp_attempts: usize,
    /// UDP timeout per attempt — default: 2500 ms
    pub udp_timeout: Duration,
    /// Maximum recursion rounds — default: 8
    pub recursion_rounds: usize,
    /// Enable debug logging for recursive resolver — default: false
    pub recursion_debug: bool,
    /// Path to root hints file (optional, uses hardcoded defaults if not set)
    pub root_hints_file: Option<PathBuf>,
    /// `PostgreSQL` database URL for loading root hints from DB (optional)
    pub database_url: Option<String>,

    /// Maximum EDNS payload size for UDP responses (default: 1232)
    ///
    /// Responses exceeding this limit will be truncated (TC=1), forcing the
    /// client to retry over TCP. Prevents DNS amplification attacks.
    pub max_edns_payload_size: u16,

    /// Client IP addresses allowed to request AXFR/IXFR. Empty means deny all.
    pub transfer_allow: Vec<IpAddr>,
}

impl DnsConfig {
    /// Load configuration from environment variables with sensible defaults.
    pub fn from_env() -> Self {
        Self {
            recursion_enabled: env_bool("DNS_RECURSION_ENABLED", false),
            soa_mname: env_string("DNS_SOA_MNAME", "ns1.hackflare.net."),
            soa_rname: env_string("DNS_SOA_RNAME", "dns.hackflare.net."),
            soa_refresh: env_u32("DNS_SOA_REFRESH", 3600),
            soa_retry: env_u32("DNS_SOA_RETRY", 600),
            soa_expire: env_u32("DNS_SOA_EXPIRE", 604_800),
            soa_minimum: env_u32("DNS_SOA_MINIMUM", 3_600),
            soa_ttl: env_u32("DNS_SOA_TTL", 3600),
            nameservers: env_list("DNS_NAMESERVERS", default_nameservers()),
            udp_attempts: env_usize("DNS_UDP_ATTEMPTS", 4).max(1),
            udp_timeout: Duration::from_millis(env_u64("DNS_UDP_TIMEOUT_MS", 2500)),
            recursion_rounds: env_usize("DNS_RECURSION_ROUNDS", 8).max(1),
            recursion_debug: env_bool("DNS_RECURSION_DEBUG", false),
            root_hints_file: env::var("ROOT_HINTS_FILE").ok().map(PathBuf::from),
            database_url: env::var("DATABASE_URL").ok(),
            max_edns_payload_size: env_u16("DNS_MAX_EDNS_PAYLOAD_SIZE", 1232),
            transfer_allow: env_ip_list("DNS_TRANSFER_ALLOW"),
        }
    }

    /// Create a new config with all defaults (useful for testing).
    #[must_use]
    pub fn default_config() -> Self {
        Self {
            recursion_enabled: false,
            soa_mname: "ns1.hackflare.net.".to_string(),
            soa_rname: "dns.hackflare.net.".to_string(),
            soa_refresh: 3600,
            soa_retry: 600,
            soa_expire: 604_800,
            soa_minimum: 3_600,
            soa_ttl: 3600,
            nameservers: default_nameservers(),
            udp_attempts: 4,
            udp_timeout: Duration::from_millis(2500),
            recursion_rounds: 8,
            recursion_debug: false,
            root_hints_file: None,
            database_url: None,
            max_edns_payload_size: 1232,
            transfer_allow: Vec::new(),
        }
    }
}

// Helper functions for environment variable parsing
pub fn default_nameservers() -> Vec<String> {
    vec![
        "ns1.hackflare.net.".to_string(),
        "ns2.hackflare.net.".to_string(),
    ]
}

pub fn env_bool(name: &str, default: bool) -> bool {
    env::var(name).ok().map_or(default, |v| {
        let v = v.trim().to_ascii_lowercase();
        v == "1" || v == "true" || v == "yes" || v == "on"
    })
}

fn env_u32(name: &str, default: u32) -> u32 {
    env::var(name)
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(default)
}

fn env_string(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_string())
}

pub fn env_list(name: &str, default: Vec<String>) -> Vec<String> {
    match env::var(name) {
        Ok(v) => {
            let items = parse_list(&v);
            if items.is_empty() { default } else { items }
        }
        Err(_) => default,
    }
}

pub fn parse_list(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn env_ip_list(name: &str) -> Vec<IpAddr> {
    env::var(name)
        .ok()
        .into_iter()
        .flat_map(|value| parse_list(&value))
        .filter_map(|value| match value.parse() {
            Ok(ip) => Some(ip),
            Err(_) => {
                eprintln!("[hackflare:dns] ignoring invalid IP in {name}: {value}");
                None
            }
        })
        .collect()
}

fn env_u16(name: &str, default: u16) -> u16 {
    env::var(name)
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(default)
}

fn env_u64(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

fn env_usize(name: &str, default: usize) -> usize {
    env::var(name)
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(default)
}
