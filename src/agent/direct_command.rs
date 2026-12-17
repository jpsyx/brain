//! Shared reasoning about a configured frontend launch command.
//!
//! A frontend can only claim it *strictly* applied a launch flag when Brain is
//! the one appending that flag to a plain invocation of the frontend's own
//! executable. A wrapper (a shell one-liner, a script, an alias-like command
//! that already passes the same flag) may rewrite, drop, or duplicate what
//! Brain appends, so the honest report for one of those is advisory.

mod options;
mod prefix;

#[cfg(test)]
mod tests;

pub(crate) use options::{
    CLAUDE_GRAMMAR, CODEX_GRAMMAR, CommandGrammar, OPENCODE_GRAMMAR, PI_GRAMMAR,
};
pub(super) use prefix::{is_env_assignment, is_shell_name};

/// A validated, literal frontend command before shell requoting or direct exec.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct LiteralCommand {
    pub(crate) assignments: Vec<(String, String)>,
    pub(crate) executable: std::path::PathBuf,
    pub(crate) args: Vec<String>,
    wrapper: bool,
}

impl LiteralCommand {
    #[cfg(test)]
    pub(super) fn from_parts(
        assignments: Vec<(String, String)>,
        executable: std::path::PathBuf,
        args: Vec<String>,
        wrapper: bool,
    ) -> Self {
        Self {
            assignments,
            executable,
            args,
            wrapper,
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn is_wrapper(&self) -> bool {
        self.wrapper
    }

    /// Render the normalized command for a shell boundary, quoting each word at most once.
    #[must_use]
    pub(crate) fn render_shell(&self) -> String {
        let mut parts = Vec::with_capacity(self.assignments.len() + 1 + self.args.len());
        for (name, value) in &self.assignments {
            parts.push(format!("{name}={}", shell_word(value)));
        }
        parts.push(shell_word(&self.executable.to_string_lossy()));
        for argument in &self.args {
            parts.push(shell_word(argument));
        }
        parts.join(" ")
    }
}

impl std::fmt::Debug for LiteralCommand {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("LiteralCommand")
            .field("assignments_n", &self.assignments.len())
            .field("args_n", &self.args.len())
            .field("wrapper", &self.wrapper)
            .finish_non_exhaustive()
    }
}

/// Parse and normalize a configured frontend command once without executing it.
pub(crate) fn parse_launch(
    kind: crate::agent::AgentKind,
    raw: &str,
) -> Result<LiteralCommand, crate::agent::AgentError> {
    let words = parse_words(raw).ok_or_else(|| {
        options::invalid_command(
            kind,
            "unsupported shell syntax, control bytes, or unterminated quote",
        )
    })?;
    let extracted = prefix::extract_prefix(kind, &words)?;
    let parsed = options::parse_options(kind, &extracted.args)?;
    let grammar = crate::agent::registration(kind).command_grammar();
    let wrapper = extracted.executable_name != grammar.executable;
    Ok(LiteralCommand {
        assignments: extracted.assignments,
        executable: extracted.executable,
        args: options::flatten_options(&parsed, false),
        wrapper,
    })
}

fn shell_word(value: &str) -> String {
    if is_shell_safe_bare(value) {
        value.to_owned()
    } else {
        crate::agent::frontend::shell_quote(value)
    }
}

fn is_shell_safe_bare(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b'-' | b'_' | b'.' | b'/' | b':' | b'+' | b'@' | b',')
        })
}

/// Whether `command` is a direct invocation of `executable` that leaves every
/// flag in `owned_flags` for Brain to supply.
///
/// `--` is treated as owned whenever it appears in `owned_flags`: a command
/// that already ends option parsing cannot receive Brain's own arguments.
pub(super) fn is_direct_invocation(command: &str, executable: &str, owned_flags: &[&str]) -> bool {
    let Some(arguments) = parse(command) else {
        return false;
    };
    let Some(program) = arguments.first() else {
        return false;
    };
    if std::path::Path::new(program)
        .file_name()
        .and_then(|name| name.to_str())
        != Some(executable)
    {
        return false;
    }
    !arguments.iter().skip(1).any(|argument| {
        owned_flags.iter().any(|flag| {
            argument == flag || (*flag != "--" && argument.starts_with(&format!("{flag}=")))
        })
    })
}

/// Split a command the way a shell would, refusing anything a shell would treat
/// as more than one plain word list.
///
/// Returns `None` for any expansion, redirection, substitution, control
/// character, or unterminated quote: Brain cannot reason about what those
/// produce, so the caller must fall back to the cautious answer.
pub(super) fn parse(command: &str) -> Option<Vec<String>> {
    Some(
        parse_words(command)?
            .into_iter()
            .map(|word| word.value)
            .collect(),
    )
}

pub(super) struct Word {
    pub(super) value: String,
    pub(super) span: std::ops::Range<usize>,
    #[cfg(test)]
    pub(super) quoted: bool,
    pub(super) quoted_before_equals: bool,
}

pub(super) fn parse_words(command: &str) -> Option<Vec<Word>> {
    #[derive(Clone, Copy)]
    enum Quote {
        None,
        Single,
        Double,
    }

    if command
        .chars()
        .any(|character| character.is_control() && character != '\t')
    {
        return None;
    }

    let mut arguments = Vec::new();
    let mut argument = String::new();
    let mut quote = Quote::None;
    let mut escaped = false;
    let mut started = false;
    #[cfg(test)]
    let mut quoted = false;
    let mut quoted_before_equals = false;
    let mut saw_equals = false;
    let trimmed_start = command.trim_start_matches([' ', '\t']);
    let offset = command.len() - trimmed_start.len();
    let trimmed = trimmed_start.trim_end_matches([' ', '\t']);
    let trimmed_end = offset + trimmed.len();
    let mut start = 0;
    for (index, character) in trimmed.char_indices() {
        let index = index + offset;
        if !started {
            start = index;
        }
        if escaped {
            if matches!(quote, Quote::Double) && !matches!(character, '\\' | '"' | '$' | '`') {
                argument.push('\\');
            }
            if character == '=' {
                saw_equals = true;
            }
            argument.push(character);
            escaped = false;
            started = true;
            continue;
        }
        match quote {
            Quote::Single => {
                if character == '\'' {
                    quote = Quote::None;
                } else {
                    if character == '=' {
                        saw_equals = true;
                    }
                    argument.push(character);
                }
                started = true;
            }
            Quote::Double => match character {
                '"' => quote = Quote::None,
                '\\' => {
                    escaped = true;
                    #[cfg(test)]
                    {
                        quoted = true;
                    }
                    if !saw_equals {
                        quoted_before_equals = true;
                    }
                }
                '$' | '`' => return None,
                _ => {
                    if character == '=' {
                        saw_equals = true;
                    }
                    argument.push(character);
                    started = true;
                }
            },
            Quote::None => match character {
                '\'' => {
                    quote = Quote::Single;
                    started = true;
                    #[cfg(test)]
                    {
                        quoted = true;
                    }
                    if !saw_equals {
                        quoted_before_equals = true;
                    }
                }
                '"' => {
                    quote = Quote::Double;
                    started = true;
                    #[cfg(test)]
                    {
                        quoted = true;
                    }
                    if !saw_equals {
                        quoted_before_equals = true;
                    }
                }
                '\\' => {
                    escaped = true;
                    started = true;
                    #[cfg(test)]
                    {
                        quoted = true;
                    }
                    if !saw_equals {
                        quoted_before_equals = true;
                    }
                }
                ' ' | '\t' => {
                    if started {
                        arguments.push(Word {
                            value: std::mem::take(&mut argument),
                            span: start..index,
                            #[cfg(test)]
                            quoted,
                            quoted_before_equals,
                        });
                        started = false;
                        #[cfg(test)]
                        {
                            quoted = false;
                        }
                        quoted_before_equals = false;
                        saw_equals = false;
                    }
                }
                ';' | '|' | '&' | '<' | '>' | '(' | ')' | '#' | '$' | '`' | '*' | '?' | '['
                | ']' | '{' | '}' | '~' => return None,
                _ => {
                    if character == '=' {
                        saw_equals = true;
                    }
                    argument.push(character);
                    started = true;
                }
            },
        }
    }
    if escaped || !matches!(quote, Quote::None) {
        return None;
    }
    if started {
        arguments.push(Word {
            value: argument,
            span: start..trimmed_end,
            #[cfg(test)]
            quoted,
            quoted_before_equals,
        });
    }
    Some(arguments)
}

/// A literal command prefix whose executable will receive appended options.
pub(super) fn accepts_appended_options(command: &str) -> bool {
    let Some(words) = parse(command) else {
        return false;
    };
    let mut words = words.iter().skip_while(|word| assignment(word));
    let Some(mut executable) = words.next() else {
        return false;
    };
    if std::path::Path::new(executable)
        .file_name()
        .is_some_and(|name| name == "env")
    {
        let Some(program) = words.find(|word| !assignment(word)) else {
            return false;
        };
        executable = program;
    }
    !executable.starts_with('-')
        && !std::path::Path::new(executable)
            .file_name()
            .is_some_and(|name| {
                ["sh", "bash", "zsh", "dash", "fish", "csh", "ksh"]
                    .iter()
                    .any(|shell| name == *shell)
            })
        && !words.any(|word| word == "--")
}

fn assignment(word: &str) -> bool {
    prefix::is_env_assignment(word)
}
