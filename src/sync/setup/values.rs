//! The three Backblaze values setup writes: from flags (the application key
//! also from `BRAIN_B2_APP_KEY`), then from the existing `sync` block, or
//! asked for on a terminal.

use anyhow::{Result, bail};

use crate::cli::SetupCredentials;
use crate::sync::config::SyncConfig;
use crate::theme::Theme;

/// The bucket and its application key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Values {
    pub bucket: String,
    pub key_id: String,
    pub app_key: String,
}

/// Without a terminal: each value from its flag, otherwise from the
/// existing block. Pure.
///
/// # Errors
///
/// When a value is in neither: the message names the flags.
pub(super) fn without_terminal(
    flags: &SetupCredentials,
    existing: &SyncConfig,
    workspace: &str,
) -> Result<Values> {
    let pick = |flag: &Option<String>, current: &str| {
        flag.as_deref()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(current)
            .to_owned()
    };
    let values = Values {
        bucket: pick(&flags.b2_bucket, &existing.b2_bucket),
        key_id: pick(&flags.b2_key_id, &existing.b2_key_id),
        app_key: pick(&flags.b2_app_key, &existing.b2_app_key),
    };
    if [&values.bucket, &values.key_id, &values.app_key]
        .iter()
        .any(|value| value.trim().is_empty())
    {
        bail!(
            "setup needs the bucket and its application key; without a terminal, pass them: `{env}=<key> brain sync setup -w {workspace} --b2-bucket <name> --b2-key-id <id>`. The key in `{env}` stays out of the process list; `--b2-app-key <key>` also works.",
            env = crate::cli::B2_APP_KEY_ENV
        );
    }
    Ok(values)
}

/// On a terminal: the bucket walkthrough when no bucket was given, then a
/// prompt for each value not given as a flag, defaulting to the existing
/// one.
///
/// # Errors
///
/// When the terminal cannot be read.
pub(super) fn on_terminal(
    flags: &SetupCredentials,
    existing: &SyncConfig,
    theme: Theme,
) -> Result<Values> {
    if flags.b2_bucket.is_none() && !super::ask_has_bucket(theme)? {
        println!("{}", theme.heading("\nBackblaze bucket walkthrough"));
        println!("\n{}", super::bucket_walkthrough());
        super::prompt(
            &theme.prompt("Press Enter once your bucket and application key are ready"),
            "",
        )?;
    }
    let missing = [&flags.b2_bucket, &flags.b2_key_id, &flags.b2_app_key]
        .iter()
        .any(|flag| flag.is_none());
    if missing {
        println!("\nEnter your bucket details (from the Backblaze console):");
    }
    let ask = |flag: &Option<String>, label: &str, current: &str| {
        flag.as_ref().map_or_else(
            || super::prompt(&theme.prompt(label), current),
            |value| Ok(value.clone()),
        )
    };
    Ok(Values {
        bucket: ask(&flags.b2_bucket, "B2 bucket name", &existing.b2_bucket)?,
        key_id: ask(&flags.b2_key_id, "B2 keyID", &existing.b2_key_id)?,
        app_key: ask(&flags.b2_app_key, "B2 applicationKey", &existing.b2_app_key)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flags(
        bucket: Option<&str>,
        key_id: Option<&str>,
        app_key: Option<&str>,
    ) -> SetupCredentials {
        SetupCredentials {
            b2_bucket: bucket.map(str::to_owned),
            b2_key_id: key_id.map(str::to_owned),
            b2_app_key: app_key.map(str::to_owned),
        }
    }

    #[test]
    fn flags_win_and_the_existing_block_fills_the_rest() {
        let existing = SyncConfig {
            b2_bucket: "old".to_owned(),
            b2_key_id: "old-id".to_owned(),
            b2_app_key: "old-key".to_owned(),
            ..SyncConfig::default()
        };

        let values =
            without_terminal(&flags(Some("new"), None, None), &existing, "family").expect("values");

        assert_eq!(
            values,
            Values {
                bucket: "new".to_owned(),
                key_id: "old-id".to_owned(),
                app_key: "old-key".to_owned(),
            }
        );
    }

    #[test]
    fn a_missing_value_without_a_terminal_names_every_flag() {
        let error = without_terminal(
            &flags(Some("bucket"), None, None),
            &SyncConfig::default(),
            "family",
        )
        .expect_err("no key");

        let text = error.to_string();
        for needle in [
            "`BRAIN_B2_APP_KEY=<key> brain sync setup -w family --b2-bucket <name> --b2-key-id <id>`",
            "--b2-app-key",
        ] {
            assert!(text.contains(needle), "{text}");
        }
    }
}
