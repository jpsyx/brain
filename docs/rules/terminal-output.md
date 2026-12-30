# Terminal output and interaction

Read this before changing a command, prompt, progress message or terminal
display. Keep common actions easy to discover and output easy to scan.

## Support scripts and interactive use

Give every action a noninteractive CLI path with flags or subcommands for
all inputs. When a person omits required values, guide them through themed
prompts. For example, `brain sync setup` offers a walkthrough and accepts the
same values through flags.

## Show progress by default

Before each potentially slow phase, print a concise, factual line saying
what Brain will do. Name the root, remote or file family when useful.
Cover file checks, network requests, locks, tool discovery, merges and
child processes. Keep progress deterministic and reserve detailed logs for
`--verbose`.

Send progress and diagnostics to stderr. Preserve the
[output channels](../../AGENTS.md#output-channels) so scripts can consume
stdout and the TUI can render directly to the terminal.

## Style the CLI by meaning

Use [`Theme::active()`](../../src/theme.rs) for all non-TUI CLI color,
including prompts, gates and errors. Use color sparingly to guide the eye.

| Content | Theme token |
| --- | --- |
| Section heading | `heading` |
| Key or command name | `accent` |
| Value | `value` |
| Hint or secondary detail | `muted` |
| Progress or result | `info`, `success`, `warning`, `error` |
| Interactive prompt label | `prompt` |

Keep ANSI codes and theme selection inside `Theme`. Assume dark terminals
and use bright, high-contrast colors. The contrast test guards against
dark foregrounds such as plain blue `34`. Choose future palettes in
`Theme::active()`.

Color turns off when stderr is not a TTY or `NO_COLOR` is set. Use
`Theme::dark(false)` in tests that assert plain text.
