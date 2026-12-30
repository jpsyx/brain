# Shortcuts, the command palette and TUI settings

Read this before changing a shortcut, a palette command or a setting that
can change while the TUI is running. A hotkey is a shortcut. Every shortcut
that performs an action must have a matching palette command in the same
change. Commands may also be available only through the palette.

## Keep commands reachable

The palette lists every command from every view. Only a missing workspace
capability can remove a row, such as assignment controls in a single-member
workspace. The current selection changes the wording and the first step of
the action. If a task or entry is missing, open a picker for it.

1. Declare the action in [the command vocabulary](../../src/tui/palette/command/mod.rs).
   Set its [catalog order](../../src/tui/palette/command/catalog.rs),
   [wording](../../src/tui/palette/command/naming.rs) and
   [label elision](../../src/tui/palette/command/labels.rs).
2. For an action on a target, use `PaletteContext::task_target` or
   `entry_target` in [context resolution](../../src/tui/palette/context.rs)
   and the matching [target picker](../../src/tui/palette/target.rs).
   Keep the action in [the shared handlers](../../src/tui/app_actions/).
3. Route each key through `App::execute_command` or
   `App::execute_global_action` so the shortcut and palette run the same code.

## Keep bindings and hints in sync

- Update the pure classifiers in [main_view.rs](../../src/main_view.rs) and
  [keymap.rs](../../src/tui/keymap.rs), the [shortcut table](../../src/tasks/shortcuts/table.rs)
  and `compact_footer_line` in [chrome.rs](../../src/tasks/render/chrome.rs).
- List every command the key runs in its row's `commands` field.
  The [guard tests](../../src/tasks/shortcuts/tests.rs) check palette coverage
  and pin the exemptions. Reserve empty lists for keys without a command,
  such as navigation, scrolling or captive modal input. Explain each in
  `desc` and review any change to the exemptions explicitly.
- For every directly bound row, update `shortcut_for` in
  [the command module](../../src/tui/palette/command/mod.rs). The dimmed
  `[…]` hint must show the actual binding.

## Keep startup and runtime settings in sync

For every toggleable TUI setting, provide both a CLI startup choice and a
global palette command in the same change. This applies whichever side
you add first. Choose one [source for the startup value](../config.md#deciding-which-store-owns-a-new-variable).

| Lifetime | Startup choice |
| --- | --- |
| Shared across the workspace's machines | `brain config` |
| Specific to this machine | `brain env` |
| One invocation | A CLI flag |

Do not add a second flag for a stored setting. Thread startup state through
`run_tui` and [the runtime builder](../../src/tui/runtime/builder.rs) to
`App::new`. Both paths must use the same pure decision and the same live
field. Binary rows name the next action, such as **Disable daily triage
alert** when enabled and **Enable daily triage alert** when disabled.

For a config-backed toggle, update the live field and save the workspace
setting in one action. On write failure, keep the live change and tell the
user that it applies only to this session. See
[`toggle_daily_triage_alert`](../../src/tui/app_actions/global.rs).

Update [keybindings](../keybindings.md) and [features](../features.md) in
the same change. Apply any other matching rows in the
[documentation checklist](../README.md#documentation-checklist).
