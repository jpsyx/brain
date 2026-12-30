//! Single-line error chains and argv redaction for log lines.

/// Flatten an error and its full cause chain onto one line.
#[must_use]
pub fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![single_line(&error.to_string())];
    let mut source = error.source();
    while let Some(cause) = source {
        let text = single_line(&cause.to_string());
        if parts.last().is_none_or(|last| last != &text) {
            parts.push(text);
        }
        source = cause.source();
    }
    parts.join(": ")
}

fn single_line(text: &str) -> String {
    text.chars()
        .map(|character| {
            if character == '\n' || character == '\r' {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Redact private command-line values before they cross the logging boundary.
#[must_use]
pub fn redact_argv(argv: &[String]) -> Vec<String> {
    let mut redact_next = false;
    let released = released_session(argv).unwrap_or(argv.len());
    argv.iter()
        .enumerate()
        .map(|(index, argument)| {
            if redact_next {
                redact_next = false;
                return "[REDACTED]".to_owned();
            }
            if let Some((flag, _)) = argument.split_once('=')
                && is_private_setup_flag(flag)
            {
                return format!("{flag}=[REDACTED]");
            }
            if is_private_setup_flag(argument) {
                redact_next = true;
                return argument.clone();
            }
            if let Some((name, _)) = argument.split_once('=')
                && {
                    let canonical = crate::settings::normalize_name(name);
                    is_private_receiver_field(&canonical) || crate::env::is_sensitive(&canonical)
                }
            {
                return format!("{name}=[REDACTED]");
            }
            if index >= released && !argument.starts_with('-') {
                return short_session_id(argument);
            }
            argument.clone()
        })
        .collect()
}

/// Where the arguments of `brain server release` begin. They name a session by
/// its full ID, and a log holds only the first 8 characters of one.
fn released_session(argv: &[String]) -> Option<usize> {
    let server = argv.iter().position(|argument| argument == "server")?;
    let release = argv[server..]
        .iter()
        .position(|argument| argument == "release")?;
    Some(server + release + 1)
}

fn short_session_id(argument: &str) -> String {
    const LAUNCH: &str = "launch:";
    let (prefix, id) = argument
        .strip_prefix(LAUNCH)
        .map_or(("", argument), |id| (LAUNCH, id));
    let id = id.chars().take(8).collect::<String>();
    format!("{prefix}{id}")
}

fn is_private_setup_flag(value: &str) -> bool {
    matches!(
        value,
        "--public-url"
            | "--twilio-account-sid"
            | "--twilio-auth-token"
            | "--twilio-from-number"
            | "--resend-sending-api-key"
            | "--resend-from-email"
            | "--resend-webhook-signing-secret"
            | "--phone"
            | "--email"
            | "--response-email"
            | "--user-name"
            | "--b2-key-id"
            | "--b2-app-key"
    )
}

fn is_private_receiver_field(value: &str) -> bool {
    matches!(
        value,
        "brain_receiver_public_url"
            | "twilio_account_sid"
            | "twilio_auth_token"
            | "twilio_from_number"
            | "resend_sending_api_key"
            | "resend_full_access_api_key"
            | "resend_from_email"
            | "resend_webhook_signing_secret"
    )
}
