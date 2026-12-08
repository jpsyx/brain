import type { StatsReport } from "../brain/shapes.ts";

const WEEKDAYS = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
] as const;

function _pad(value: number): string {
  return String(value).padStart(2, "0");
}

/**
 * The local date and time as the model should read it.
 *
 * @param now The moment to describe.
 * @returns For example `Sunday 2026-12-06, 16:58`.
 */
export function formatClock(now: Date): string {
  const date = `${now.getFullYear()}-${_pad(now.getMonth() + 1)}-${_pad(now.getDate())}`;
  return `${WEEKDAYS[now.getDay()]} ${date}, ${_pad(now.getHours())}:${_pad(now.getMinutes())}`;
}

/**
 * The `<workspace>` section of the system prompt. It holds only facts that
 * rarely change, because a change here makes the model re-read everything
 * after it. Counts and the clock go in the facts message instead.
 *
 * @param options The stats, or undefined when brain could not report them.
 * @returns The section text.
 */
export function buildWorkspaceSection(options: {
  stats: StatsReport | undefined;
}): string {
  const { stats } = options;
  if (stats === undefined) {
    return "Workspace facts are unavailable right now. The tools still work.";
  }
  const types =
    stats.tasks.types.length === 0 ? "none yet" : stats.tasks.types.join(", ");
  return [
    `Workspace: ${stats.workspace}`,
    `Task categories in use: ${types}. Use "unassigned" when none fits.`,
  ].join("\n");
}

/**
 * The hidden message added to each request: everything that changes often.
 * It sits at the end of the conversation, so the cached prompt above it
 * stays valid.
 *
 * @param options The clock, and the stats when brain reported them.
 * @returns The message text.
 */
export function buildFactsMessage(options: {
  now: Date;
  stats: StatsReport | undefined;
}): string {
  const { now, stats } = options;
  const clock = `Now: ${formatClock(now)} local time.`;
  if (stats === undefined) {
    return clock;
  }
  const { tasks, habits, projects, inbox } = stats;
  return [
    clock,
    `Tasks: ${tasks.open} open, ${tasks.due_today} due today, ${tasks.overdue} overdue, ${tasks.mit} MIT, ${tasks.waiting} waiting, ${tasks.backlog} in backlog.`,
    `Habits: ${habits.due_today} due today, ${habits.done_today} done.`,
    `Projects: ${projects.open} open.`,
    `In-basket: ${inbox.capture_items} capture items, ${inbox.scratch_lines} scratch lines.`,
  ].join("\n");
}
