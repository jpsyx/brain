use std::io::{Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixListener;
use std::thread;
use std::time::Duration;

use brain::server::control::{ControlResponse, ServerClient, codec};
use brain::server::lifecycle::{ServerGeneration, ServerPaths};

#[test]
fn a_tui_list_from_a_replaced_generation_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let paths = ServerPaths::from_home(home.path());
    std::fs::create_dir_all(paths.directory()).unwrap();
    let listener = UnixListener::bind(paths.control_socket()).unwrap();
    let generation = ServerGeneration::new();
    let worker = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let mut request = Vec::new();
        stream.read_to_end(&mut request).unwrap();
        let request: serde_json::Value = codec::decode(&request).unwrap();
        assert_eq!(request["request"]["action"], "live-tuis");
        assert_eq!(request["request"]["generation"], generation.to_string());
        stream
            .write_all(
                &codec::encode(&ControlResponse::LiveTuis {
                    generation: ServerGeneration::new(),
                    tuis: Vec::new(),
                    omitted: false,
                })
                .unwrap(),
            )
            .unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
    });
    let result = ServerClient::new(paths).live_tuis(generation);
    worker.join().unwrap();
    let error = result.expect_err("a replacement cannot answer for the requested generation");
    assert_eq!(
        error.to_string(),
        "shared brain server generation changed while listing TUIs"
    );
}
