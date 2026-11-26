// `up` (plan unit M6.1): every complete legacy `sync` block is bound to
// the new engine once, and every complete block gains the store's exclude.

#[test]
fn up_binds_only_complete_sync_blocks() {
    let disabled = json!({"enabled": false, "b2_bucket": BUCKET});
    let switched_off = complete(BUCKET, &json!({"enabled": false}));
    let partial = json!({"enabled": true, "b2_bucket": BUCKET, "b2_key_id": "fixture-id"});
    let machine = Machine::new(&[
        ("north", NORTH, Some(complete(BUCKET, &json!({})))),
        ("south", SOUTH, None),
        ("east", EAST, Some(disabled.clone())),
        ("west", WEST, Some(partial.clone())),
        ("centre", CENTRE, Some(switched_off.clone())),
    ]);

    assert_ok(&machine.upgrade(), "the upgrade");

    let north = machine.sync("north");
    assert_eq!(north["protocol"], 2);
    assert_eq!(north["v2_path"], "brain-sync-v2");
    assert_eq!(north["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(machine.sync("south"), Value::Null);
    assert_eq!(machine.sync("east"), disabled);
    assert_eq!(machine.sync("west"), partial);
    assert_eq!(
        machine.sync("centre"),
        switched_off,
        "complete but disabled"
    );
}

#[test]
fn up_is_idempotent_and_keeps_other_keys() {
    let extra = json!({
        "debounce_ms": 200,
        "max_size": "100M",
        "exclude": ["**/scratch/**"],
        "a_future_key": {"nested": [1, 2]},
    });
    let machine = Machine::new(&[("north", NORTH, Some(complete(BUCKET, &extra)))]);

    assert_ok(&machine.upgrade(), "the upgrade");
    let first = machine.registry_bytes();
    assert_ok(&machine.reconcile(), "the first reconcile");
    assert_ok(&machine.reconcile(), "the second reconcile");

    assert_eq!(
        machine.registry_bytes(),
        first,
        "a bound registry is left alone"
    );
    let north = machine.sync("north");
    assert_eq!(north["debounce_ms"], 200);
    assert_eq!(north["max_size"], "100M");
    assert_eq!(north["a_future_key"], json!({"nested": [1, 2]}));
    assert_eq!(north["b2_app_key"], "fixture-key");
    assert_eq!(north["exclude"], json!(["**/scratch/**", STORE_EXCLUDE]));
    assert_eq!(north["protocol"], 2);
}

#[test]
fn up_adds_the_store_exclude_exactly_once() {
    let machine = Machine::new(&[
        (
            "north",
            NORTH,
            Some(complete(BUCKET, &json!({"exclude": [STORE_EXCLUDE]}))),
        ),
        (
            "south",
            SOUTH,
            Some(complete("pinned", &json!({"protocol": 1}))),
        ),
    ]);

    assert_ok(&machine.upgrade(), "the upgrade");
    assert_ok(&machine.reconcile(), "a reconcile");

    assert_eq!(machine.sync("north")["exclude"], json!([STORE_EXCLUDE]));
    let south = machine.sync("south");
    assert_eq!(south["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(south["protocol"], 1, "the pin is kept");

    assert_ok(&machine.downgrade(&[]), "the downgrade");

    assert_eq!(machine.sync("north")["exclude"], json!([STORE_EXCLUDE]));
    assert_eq!(machine.sync("south")["exclude"], json!([STORE_EXCLUDE]));
}

#[test]
fn up_leaves_an_explicit_protocol_alone() {
    let machine = Machine::new(&[
        (
            "north",
            NORTH,
            Some(complete(BUCKET, &json!({"protocol": 1}))),
        ),
        (
            "south",
            SOUTH,
            Some(complete("future", &json!({"protocol": 3}))),
        ),
        (
            "east",
            EAST,
            Some(complete(
                "bound",
                &json!({"protocol": 2, "v2_path": "store"}),
            )),
        ),
    ]);

    assert_ok(&machine.upgrade(), "the upgrade");

    let north = machine.sync("north");
    assert_eq!(north["protocol"], 1);
    assert!(north.get("v2_path").is_none(), "{north}");
    let south = machine.sync("south");
    assert_eq!(south["protocol"], 3);
    assert!(south.get("v2_path").is_none(), "{south}");
    let east = machine.sync("east");
    assert_eq!(east["protocol"], 2);
    assert_eq!(east["v2_path"], "store");
    assert_eq!(east["exclude"], json!(["/store/**"]));
}
