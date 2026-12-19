//! The versioned, machine-global workspace registry.

mod lock;
mod migrate;
mod model;
mod select;
mod store;
mod upgrade;
pub(crate) use upgrade::{
    downgrade_to_v4 as downgrade_registry_to_v4, upgrade_to_current as upgrade_registry_to_current,
};
mod validate;

pub use migrate::{MigrationOutcome, migrate_legacy};
pub(crate) use migrate::{known_legacy_root, migrate_legacy_with};
pub use model::{
    MachineRegistry, REGISTRY_SCHEMA_VERSION, ReceiverAction, WorkspaceRecord, receiver_transition,
};
pub use select::SelectedWorkspace;
pub use store::RegistryStore;
pub use validate::{RegistryError, RegistryOperation, validate_registry};

#[cfg(test)]
mod tests;
