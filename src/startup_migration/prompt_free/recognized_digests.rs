//! Prior shipped / M2 (`0.122.x`) lowercase SHA-256 digests for managed
//! workspace lifecycle scripts.
//!
//! Recognizing exact historical SHA-256 digests lets patch upgrades across
//! `0.122.x` reconcile managed bridges cleanly without bloating the binary with
//! full historical copies, while still failing closed on unrecognized user
//! edits and symlinks.

pub(super) const START_HOOK_PRIOR_SHA256: &[&str] = &[
    // 0.122.0
    "fb20d23b5b03ca60606c0ea7359c5f7c9023a637348c1af2503ffdd9f94acda8",
    // 0.122.1
    "d605457487e89364098ad9f8a851781286b528e0b2c0ab51ee7df84f8088d202",
    // 0.122.2
    "80cbd5653137597867a7603a20e1fcfa7a4064125030990cad72ec5924d2540a",
    // 0.122.3
    "5d870dab3495137ffab41a0939cfef6a6fda85b4a8dde9cc9d940e4ab0d22ccd",
    // 0.122.4
    "6e69a48d9a37a97a9820e62080cca88029f7d50f52204a3a75006a86103931fc",
    // 0.122.5
    "6aded62d708609248a8dfcf36a9a9cba163db05fc9cdcc2a94bdcf830f3e1637",
    // 0.122.6..=0.122.59
    "5b6a0354264e322845593686a12b8d8ec12eff2042943817a52217b253c046ec",
    // 0.122.60
    "9f647950fbeac930bee2cdd39e0a53f94da5a740e01cb74434bdeba9674d4ce3",
];

pub(super) const STOP_HOOK_PRIOR_SHA256: &[&str] = &[
    // 0.122.0
    "66195a3e587274977bbce7b1179486c5a4d53de36608b417ea2ce97266d6b0b3",
    // 0.122.1
    "ec8736c09fd0a95630a00111b3698c878b131cbc42d212a262000f4a93dbc988",
    // 0.122.2
    "5b350cf96cb426466827b111619ff133952c0a533e8b60151bf58c94d82eb93a",
    // 0.122.3
    "b6a7724d62146afa08d867e213ce484b6ba260ee44a793bf3b6ef06aeb2f6d7e",
    // 0.122.4
    "e199f516c08e11c374c557081c1331e63167926b12639e03631b82d161384d94",
    // 0.122.5
    "306e7df287cabb9cdd9ef5a41a789dbce3b12ee7d965dd3db675c04a94870984",
    // 0.122.6..=0.122.60
    "0b91df63f4bf0de7f98d3dd7e95e5b58f6ffa62a3f0ff983776558a0e513252d",
];

pub(super) const RECEIVER_BRIDGE_PRIOR_SHA256: &[&str] = &[
    // 0.122.0
    "06c2a2430efb28afb93ac1ed1f6668d0723d6c3331dee3416fc3e4413ebe24e6",
    // 0.122.1
    "fd28fd38a4f875b31deaaeb7e7a55a260513c1959709b10275f85e6b58230535",
    // 0.122.2
    "e7db662b8a65e628e5ada76b239b5a1f89e892ebcf859303c1c18752b49d735b",
    // 0.122.3
    "e148a104902d9f82586a0a5d0437dc85a248b9b641d3cd4d9639a2ab633b3e70",
    // 0.122.4
    "4ddc96a4a49fd3a2496bf487e6d013a97f484d2fd5ac565a757b2ae7fed3a970",
    // 0.122.5
    "d44d7dfda9cd34a39d80f98a0e3583839fe71c47fedf766b67853d22812de3f8",
    // 0.122.6..=0.122.60
    "d6f746e869f9743c02e946f64e4a08256f673ae2cdf8139135a5a0a2e36d6c11",
];

pub(super) const PI_EXTENSION_PRIOR_SHA256: &[&str] = &[
    // 0.122.0
    "52cb97067d4a7fd90af5e71a3b9d2300766799e9aa57ff101e926ecd2401d70f",
    // 0.122.1
    "8d6fc93fe4459fe8c57ab7eca24d9d71943dff563a211e826faa22f3ea8150a3",
    // 0.122.2
    "47aa8a3c50da0e021d6c566bef4dd9aa4dafa7d2f2b134d660f83722b6afb806",
    // 0.122.3
    "e9935e3bbf56f17d4d42c2265ea75b1989fa5bf44abeea3a9e69b303464b290b",
    // 0.122.4..=0.122.60
    "e35971f1f1753be010a1ea7353e1917370b4e10228f3bfe8bef1f589a0d9de93",
];

pub(super) const OPENCODE_PLUGIN_PRIOR_SHA256: &[&str] = &[
    // 0.122.0
    "241e5e83ad66682af0989feb0cc8611478600a1387692148459424e4ac70dcce",
    // 0.122.1
    "1ed67e25d7c2bac7de61da4bbe3977a2e40567ba999fc092d413c9da1f5ad086",
    // 0.122.2
    "41842a89c85140ac4892cd06705aa083e81fe1b96d12dfbfcf07517aa17379d1",
    // 0.122.3
    "a77c563b1f620854808c3a42649a32c66fa32622c716b3129a80d757391b1fe2",
    // 0.122.4
    "9cdaa058ed2fc510794eb324d4b05002d49e0e253f8bfe1afa089f777369eeb1",
    // 0.122.28
    "e63c2d72283ddbfdf27726785fd2631fe6cc66d9f3f7303772f1df023d4cb329",
    // 0.122.34..=0.122.59
    "2778a27721fe664c78734bc3122aaa7e68e1a20c635d77036ee39fe412fad92d",
    // 0.122.60
    "fcfe7bcfade078a17a327bd6ff99dc1294cfdf3cc2a42d2a2b896ddf94aff418",
];
