//! Plain types shared by the ownership record, its decisions and its readers.

use std::fmt::{Display, Formatter};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use crate::agent::AgentKind;

/// One run of the persistent shell. **Restart brain** makes a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TuiId(Uuid);

impl TuiId {
    #[must_use]
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Uuid::parse_str(value).ok().map(Self)
    }

    /// The eight characters status output shows.
    #[must_use]
    pub fn short(self) -> String {
        self.to_string()[..8].to_owned()
    }
}

impl Default for TuiId {
    fn default() -> Self {
        Self::new()
    }
}

impl Display for TuiId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Serialize for TuiId {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for TuiId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = String::deserialize(deserializer)?;
        Self::parse(&value).ok_or_else(|| serde::de::Error::custom("TUI ID must be a UUID"))
    }
}

/// A frontend and the session ID that frontend uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeConversation {
    pub frontend: AgentKind,
    pub native_id: String,
}

/// A hook's completed workspace binding, tied to the ownership revision it
/// claimed before writing the receipt. Never infer this revision at read time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingReceipt {
    pub tui_id: TuiId,
    pub launch_nonce: String,
    pub conversation: NativeConversation,
    pub revision: i64,
}

/// Defines an enum stored as fixed lowercase text.
macro_rules! stored_text {
    ($(#[$meta:meta])* $name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            #[must_use]
            pub fn parse(value: &str) -> Option<Self> {
                match value { $($text => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

stored_text! {
    /// What a launch is for.
    SessionRole {
        Main => "main",
        Additional => "additional",
        Skill => "skill",
        Email => "email",
        Sms => "sms",
    }
}

stored_text! {
    /// How far a launch got.
    LaunchState {
        Claimed => "claimed",
        Spawning => "spawning",
        Running => "running",
        Stopping => "stopping",
        Reserved => "reserved",
    }
}

/// An agent process. Its process group has the same ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentProcess {
    pub pid: u32,
    pub started: Option<String>,
}

/// One `tuis` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiRow {
    pub tui_id: TuiId,
    pub workspace_id: String,
    pub workspace_name: String,
    pub brain_version: String,
    pub process: AgentProcess,
    pub live_lock: String,
    pub started_at: i64,
    /// The same process has since registered a newer TUI (**Restart brain**).
    /// Read from the record, ignored when writing.
    pub superseded: bool,
}

/// One `launches` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchRow {
    pub launch_nonce: String,
    pub tui_id: TuiId,
    pub workspace_id: String,
    pub instance_id: Option<String>,
    pub tab_title: String,
    pub role: SessionRole,
    pub frontend: AgentKind,
    pub native_id: Option<String>,
    pub state: LaunchState,
    pub agent: Option<AgentProcess>,
    pub revision: i64,
}

/// A launch with the TUI that started it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub launch: LaunchRow,
    pub tui: TuiRow,
}
