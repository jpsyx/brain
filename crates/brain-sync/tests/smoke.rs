#[test]
fn the_engine_reports_the_protocol_it_speaks() {
    assert_eq!(brain_sync::PROTOCOL, 2);
}
