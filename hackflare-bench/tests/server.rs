use hackflare_bench::server::Server;

#[test]
fn child_id_defaults_to_zero_when_none() {
    let server = Server {
        child: None,
        port: 18080,
    };
    assert_eq!(server.child_id(), 0);
}
