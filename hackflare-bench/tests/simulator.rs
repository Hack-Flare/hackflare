use hackflare_bench::simulator::percentile;

#[test]
fn percentile_edges() {
    let empty: Vec<f64> = Vec::new();
    assert_eq!(percentile(&empty, 50.0), 0.0);

    let sorted = vec![1.0, 2.0, 3.0, 4.0, 5.0];
    assert_eq!(percentile(&sorted, 50.0), 3.0);
    assert_eq!(percentile(&sorted, 100.0), 5.0);
    assert_eq!(percentile(&sorted, 0.0), 1.0);
}
