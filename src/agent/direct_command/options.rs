//! Per-frontend literal option grammars, normalization, and conflict checks.

use std::collections::{BTreeMap, BTreeSet};

mod grammars;

use crate::agent::{AgentError, AgentKind};
pub(crate) use grammars::{CLAUDE_GRAMMAR, CODEX_GRAMMAR, OPENCODE_GRAMMAR, PI_GRAMMAR};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionArity {
    Flag,
    Value,
    FlagOrEqualsValue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeatability {
    Single,
    Repeatable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OptionOwnership {
    Allowed,
    BrainOwned,
    Forbidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OptionSpec {
    pub(crate) canonical: &'static str,
    pub(crate) names: &'static [&'static str],
    pub(crate) arity: OptionArity,
    pub(crate) repeat: Repeatability,
    pub(crate) ownership: OptionOwnership,
    pub(crate) probe_safe: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CommandGrammar {
    pub(crate) executable: &'static str,
    pub(crate) short_adjacent: bool,
    pub(crate) options: &'static [OptionSpec],
    pub(crate) conflicts: &'static [(&'static str, &'static str)],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParsedOption {
    canonical: &'static str,
    value: Option<String>,
    equals_only: bool,
    probe_safe: bool,
}

pub(super) fn invalid_command(kind: AgentKind, reason: &str) -> AgentError {
    let registration = crate::agent::registration(kind);
    AgentError::Frontend(format!(
        "{} command is invalid: {reason}; set `brain env set {} <command>` to a compatible literal command.",
        registration.label(),
        registration.command_key(),
    ))
}

fn find_option<'a>(
    grammar: &'a CommandGrammar,
    token: &'a str,
) -> Option<(&'a OptionSpec, Option<&'a str>)> {
    if let Some((head, value)) = token.split_once('=')
        && let Some(spec) = grammar
            .options
            .iter()
            .find(|spec| spec.names.contains(&head))
        && (head.starts_with("--")
            || grammar.short_adjacent
            || spec.arity == OptionArity::FlagOrEqualsValue)
    {
        return Some((spec, Some(value)));
    }
    if let Some(spec) = grammar
        .options
        .iter()
        .find(|spec| spec.names.contains(&token))
    {
        return Some((spec, None));
    }
    if grammar.short_adjacent
        && token.len() > 2
        && !token.starts_with("--")
        && token.is_char_boundary(2)
    {
        let prefix = &token[..2];
        if let Some(spec) = grammar
            .options
            .iter()
            .find(|spec| spec.names.contains(&prefix))
            && (spec.arity == OptionArity::Value || spec.ownership != OptionOwnership::Allowed)
        {
            return Some((spec, Some(&token[2..])));
        }
    }
    None
}

pub(super) fn parse_options(
    kind: AgentKind,
    words: &[String],
) -> Result<Vec<ParsedOption>, AgentError> {
    let grammar = crate::agent::registration(kind).command_grammar();
    let mut parsed = Vec::new();
    let mut singletons: BTreeMap<&'static str, Option<String>> = BTreeMap::new();
    let mut seen: BTreeSet<&'static str> = BTreeSet::new();
    let mut index = 0;

    while let Some(token) = words.get(index) {
        if token == "--" {
            return Err(invalid_command(
                kind,
                "premature `--` option delimiter is not allowed",
            ));
        }
        if !token.starts_with('-') || token == "-" {
            return Err(invalid_command(
                kind,
                "positional arguments and subcommands are not allowed",
            ));
        }
        let Some((spec, attached)) = find_option(grammar, token) else {
            return Err(invalid_command(kind, "unrecognized option or arity"));
        };
        match spec.ownership {
            OptionOwnership::BrainOwned => {
                return Err(invalid_command(
                    kind,
                    &format!("option `{}` is managed by Brain", spec.canonical),
                ));
            }
            OptionOwnership::Forbidden => {
                return Err(invalid_command(
                    kind,
                    &format!(
                        "option `{}` is incompatible with Brain launches",
                        spec.canonical
                    ),
                ));
            }
            OptionOwnership::Allowed => {}
        }
        let (value, equals_only) = match spec.arity {
            OptionArity::Flag => {
                if attached.is_some() {
                    return Err(invalid_command(
                        kind,
                        &format!("option `{}` does not accept a value", spec.canonical),
                    ));
                }
                (None, false)
            }
            OptionArity::FlagOrEqualsValue => (attached.map(str::to_owned), attached.is_some()),
            OptionArity::Value => {
                let value = if let Some(value) = attached {
                    value.to_owned()
                } else {
                    index += 1;
                    words
                        .get(index)
                        .ok_or_else(|| {
                            invalid_command(
                                kind,
                                &format!("option `{}` is missing a value", spec.canonical),
                            )
                        })?
                        .clone()
                };
                let keep_equals = value.starts_with('-');
                (Some(value), keep_equals)
            }
        };
        match spec.repeat {
            Repeatability::Single => {
                if let Some(existing) = singletons.get(spec.canonical) {
                    if existing != &value {
                        return Err(invalid_command(
                            kind,
                            &format!("conflicting values for option `{}`", spec.canonical),
                        ));
                    }
                } else {
                    singletons.insert(spec.canonical, value.clone());
                    parsed.push(ParsedOption {
                        canonical: spec.canonical,
                        value,
                        equals_only,
                        probe_safe: spec.probe_safe,
                    });
                }
            }
            Repeatability::Repeatable => {
                parsed.push(ParsedOption {
                    canonical: spec.canonical,
                    value,
                    equals_only,
                    probe_safe: spec.probe_safe,
                });
            }
        }
        seen.insert(spec.canonical);
        index += 1;
    }

    for &(left, right) in grammar.conflicts {
        if seen.contains(left) && seen.contains(right) {
            return Err(invalid_command(
                kind,
                &format!("options `{left}` and `{right}` conflict"),
            ));
        }
    }

    Ok(parsed)
}

pub(super) fn flatten_options(options: &[ParsedOption], probe_only: bool) -> Vec<String> {
    let mut flattened = Vec::new();
    for option in options {
        if probe_only && !option.probe_safe {
            continue;
        }
        match &option.value {
            Some(value) if option.equals_only => {
                flattened.push(format!("{}={value}", option.canonical));
            }
            Some(value) => {
                flattened.push(option.canonical.to_owned());
                flattened.push(value.clone());
            }
            None => flattened.push(option.canonical.to_owned()),
        }
    }
    flattened
}

#[cfg(test)]
mod tests;
