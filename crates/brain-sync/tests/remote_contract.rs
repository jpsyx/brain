//! Every `Remote` implementation passes the one contract in `support/contract.rs`.

mod support;

use brain_sync::testing::MemoryRemote;

#[test]
fn memory_remote() {
    let scratch = tempfile::tempdir().expect("a scratch directory");
    support::contract::check(&MemoryRemote::new(), scratch.path());
}
