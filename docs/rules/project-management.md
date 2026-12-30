# Project management log exception

The [repository instructions](../../AGENTS.md#commits) authorize automatic
commit and push to `main` only for project management bookkeeping. Check
the entire working tree before acting.

## Eligibility

- The change was made through `/repo-product-manager` and consists only of
  Markdown under `docs/product-manager/` and its `media/` attachments.
  Examples include task creation, triage, cycle planning and archiving.
- If any other change is present, leave everything for normal review. This
  includes source, tests, configuration and product documentation outside
  the log. Never separate a mixed change to make it qualify.

## For an eligible change

1. Keep the update off the working branch. Set aside the log edits as needed
   and use the `main` checkout for the commit. Follow the worktree rules.
2. Verify that the commit contains only the eligible log files. Leave
   `Cargo.toml` and `Cargo.lock` untouched. This commit has no version bump
   and triggers no release.
3. Commit with a `docs(pm):` or `chore(pm):` subject naming the task IDs,
   for example `docs(pm): add BR-3`. Push to `main` without asking.
4. Return to the exact original worktree and branch. Verify the working
   branch has no log changes from this operation, then resume the prior work.
