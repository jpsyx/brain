//! Opening an engine: the ledger, the local directories and the recovery of
//! what a previous run left half done.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;

use anyhow::{Context, bail};

use super::Engine;
use super::store::StoreCheck;
use crate::capture::Policy;
use crate::clock::Clock;
use crate::config::{EngineConfig, Paths};
use crate::discover::Discoverer;
use crate::genesis::Genesis;
use crate::join::Join;
use crate::lease::Leases;
use crate::ledger::{Ledger, PendingKind};
use crate::materialize::Materializer;
use crate::publish::Publisher;
use crate::remote::Remote;
use crate::table::TableAdapter;
use crate::testing::Hooks;
use crate::transfer::Transfers;

impl Engine {
    /// Opens the ledger and creates the local directories of contract 5.8.
    /// Refuses a staging directory on another device than the root. Paths
    /// one of `adapters` claims are documents.
    pub fn open(
        config: EngineConfig,
        remote: Box<dyn Remote>,
        adapters: Vec<Box<dyn TableAdapter>>,
        clock: Box<dyn Clock>,
    ) -> anyhow::Result<Self> {
        let paths = Paths::new(&config);
        let root = fs::metadata(&config.root)
            .with_context(|| format!("the workspace root {}", config.root.display()))?;
        if !root.is_dir() {
            bail!(
                "the workspace root {} is not a directory",
                config.root.display()
            );
        }
        for dir in [config.state_dir.as_path(), config.staging_dir.as_path()]
            .into_iter()
            .chain(paths.dirs())
        {
            fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let staging = fs::metadata(&config.staging_dir)?;
        if staging.dev() != root.dev() {
            bail!(
                "the staging directory {} is on another device than the workspace root {}",
                config.staging_dir.display(),
                config.root.display()
            );
        }
        let mut ledger = Ledger::open(&config.state_dir, config.workspace, &config.hardware)?;
        let genesis = Genesis::open(&mut ledger, config.legacy_reuse, clock.now_ms())?;
        let join = Join::open(&ledger)?;
        let policy = Policy::new(&config);
        ledger.set_policy(policy.fingerprint())?;
        // A refused exclude pattern is one row for the whole workspace.
        match policy.invalid() {
            Some(why) => ledger.set_pending(".", PendingKind::Unsupported, &why, clock.now_ms())?,
            None => ledger.clear_pending(".", &[PendingKind::Unsupported])?,
        }
        let mut engine = Self {
            workspace: config.workspace,
            actor: config.actor,
            max_delete_percent: config.max_delete_percent,
            paths,
            policy,
            ledger,
            remote,
            adapters,
            clock,
            store: StoreCheck::default(),
            hints: BTreeSet::new(),
            want_reconcile: false,
            want_discover: false,
            cycle_asked: false,
            publisher: Publisher::default(),
            discoverer: Discoverer::default(),
            materializer: Materializer::default(),
            on_applied: None,
            on_settled: None,
            recovered: Vec::new(),
            repair: None,
            hooks: Hooks::default(),
            transfers: Transfers::new_with_log(
                config.large_threshold,
                std::sync::Arc::clone(&config.log),
            ),
            leases: Leases::default(),
            genesis,
            join,
            log: config.log,
        };
        engine
            .leases
            .set_log(std::sync::Arc::clone(&engine.log));
        engine.log_line(&format!(
            "brain-sync engine: opened workspace={} root={}",
            engine.workspace,
            engine.paths.root.display()
        ));
        if let Err(error) = engine.recover() {
            engine.log_line(&format!(
                "brain-sync engine: open-time recovery failed: {error:#}"
            ));
            return Err(error);
        }
        Ok(engine)
    }
}
