import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure, reportText } from "../brain/runBrain.ts";
import type { BrainRunner } from "../brain/runBrain.ts";
import { parseAddReport, parseSetReport } from "../brain/shapes.ts";
import { capLines, compactListing, formatDue } from "./format.ts";
import { normalizeFields, normalizePriority, normalizeStatus } from "./normalize.ts";
import { stringEnum } from "./stringEnum.ts";

const PRIORITIES = ["p0", "p1", "p2", "p3", "p4"] as const;
const VIEWS = ["today", "past_due", "week", "mit", "all", "backlog", "habits"] as const;
const STATUSES = ["not_started", "in_progress", "waiting", "backlog"] as const;

/** A task listing longer than this is cut, with advice to narrow it. */
const MAX_LIST_LINES = 60;

const DATE_HELP =
  'The date as the person said it: "tomorrow", "friday", "next friday", "in 2 weeks", or YYYY-MM-DD.';

export const listTasksSchema = Type.Object({
  view: Type.Optional(
    stringEnum(VIEWS, {
      description:
        "today is due today plus overdue. Default: all open tasks.",
    }),
  ),
  search: Type.Optional(
    Type.String({ description: "Words to match in task names and notes." }),
  ),
});
export type ListTasksParams = Static<typeof listTasksSchema>;

const newTaskSchema = Type.Object({
  name: Type.String({ description: "A short title that still makes sense in a month." }),
  priority: stringEnum(PRIORITIES, {
    description: "p0 urgent, p2 normal, p4 someday. Use p2 when the person gave none.",
  }),
  due: Type.Optional(Type.String({ description: `${DATE_HELP} Leave out for no due date.` })),
  type: Type.Optional(
    Type.String({
      description:
        "One task category from <workspace>, only when the request names or clearly implies it. Leave out otherwise.",
    }),
  ),
  mit: Type.Optional(Type.Boolean({ description: "True when the person calls it a MIT." })),
  hard_deadline: Type.Optional(Type.Boolean()),
  duration_minutes: Type.Optional(Type.Integer({ minimum: 1 })),
  notes: Type.Optional(Type.String()),
  project: Type.Optional(Type.String({ description: "A project slug." })),
});
export type NewTask = Static<typeof newTaskSchema>;

export const addTasksSchema = Type.Object({
  tasks: Type.Array(newTaskSchema, { minItems: 1 }),
});
export type AddTasksParams = Static<typeof addTasksSchema>;

export const updateTaskSchema = Type.Object({
  id: Type.String({ description: "A task id such as T12, or a unique part of its name." }),
  name: Type.Optional(Type.String()),
  due: Type.Optional(Type.String({ description: `${DATE_HELP} An empty string clears it.` })),
  priority: Type.Optional(stringEnum(PRIORITIES)),
  status: Type.Optional(stringEnum(STATUSES)),
  notes: Type.Optional(Type.String({ description: "Replaces the notes." })),
  project: Type.Optional(Type.String({ description: "A project slug. Empty unlinks." })),
  duration_minutes: Type.Optional(Type.Integer({ minimum: 1 })),
});
export type UpdateTaskParams = Static<typeof updateTaskSchema>;

export const completeTasksSchema = Type.Object({
  ids: Type.Array(Type.String(), { minItems: 1, description: "Task ids such as T12. Habits use H ids." }),
});
export type CompleteTasksParams = Static<typeof completeTasksSchema>;

export const deferTaskSchema = Type.Object({
  id: Type.String({ description: "A task id such as T12, or a unique part of its name." }),
  to: Type.String({
    description: `${DATE_HELP} Or +Nd for N days after its current due date.`,
  }),
});
export type DeferTaskParams = Static<typeof deferTaskSchema>;

/**
 * Lists tasks as brain prints them, compacted.
 *
 * @param run The runner bound to the workspace.
 * @param params The view and search words.
 * @returns The listing for the model.
 */
export async function listTasks(run: BrainRunner, params: ListTasksParams): Promise<string> {
  const args = ["tasks", params.view ?? "all", "--no-tui"];
  const search = params.search?.trim() ?? "";
  if (search !== "") {
    args.push(`--search=${search}`);
  }
  const result = await run(args);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  return capLines({
    lines: compactListing(result.stdout),
    max: MAX_LIST_LINES,
    hint: "Narrow it with view or search.",
  });
}

/**
 * brain joins categories with "|", so a model-supplied "work|mit" would smuggle
 * extra categories (and the MIT flag). Rejecting is clearer than guessing which
 * half the model meant; `mit` has its own field.
 */
function _typeOf(task: Readonly<NewTask>): string {
  const type = task.type?.trim() ?? "";
  if (type.includes("|")) {
    throw new Error(
      `type must be one category without "|" (got "${type}" on "${task.name}"). Use the mit field for MITs.`,
    );
  }
  return type;
}

function _addArgs(task: Readonly<NewTask>): string[] {
  const type = _typeOf(task);
  const types = [type === "" ? "unassigned" : type, ...(task.mit === true ? ["mit"] : [])];
  const args = [
    "tasks",
    "add",
    `--name=${task.name}`,
    `--priority=${task.priority}`,
    `--type=${types.join("|")}`,
    "--json",
  ];
  const due = task.due?.trim() ?? "";
  if (due !== "") {
    args.push(`--due=${due}`);
  }
  if (task.hard_deadline === true) {
    args.push("--hard-deadline");
  }
  if (task.duration_minutes !== undefined) {
    args.push(`--duration=${task.duration_minutes}`);
  }
  if (task.notes !== undefined && task.notes !== "") {
    args.push(`--notes=${task.notes}`);
  }
  if (task.project !== undefined && task.project !== "") {
    args.push(`--project=${task.project}`);
  }
  return args;
}

/**
 * Adds tasks one at a time. When one fails, the error names the tasks already
 * added, so the model does not add them again on its retry.
 *
 * @param run The runner bound to the workspace.
 * @param params The tasks to add.
 * @returns One line per task added.
 */
export async function addTasks(run: BrainRunner, params: AddTasksParams): Promise<string> {
  const argvs = params.tasks.map(_addArgs);
  const lines: string[] = [];
  const added: string[] = [];
  for (const [index, task] of params.tasks.entries()) {
    const result = await run(argvs[index] ?? []);
    const report = result.code === 0 ? parseAddReport(result.stdout) : undefined;
    if (report === undefined && result.code === 0) {
      // brain created the task; an error here would make the model retry and duplicate it.
      added.push(task.name);
      lines.push(
        `brain added "${task.name}" but its reply was unreadable. Check with tasks_list before retrying.`,
      );
      continue;
    }
    if (report === undefined) {
      const done =
        added.length === 0 ? "" : ` Already added, do not add again: ${added.join(", ")}.`;
      throw new Error(`Could not add "${task.name}": ${describeFailure(result)}.${done}`);
    }
    report.created.forEach((created) => {
      added.push(`${created.id} ${created.name}`);
      lines.push(
        `Added ${created.id} ${created.name} · ${task.priority} · ${formatDue(created.due)}`,
      );
    });
  }
  return lines.join("\n");
}

function _setArgs(params: Readonly<UpdateTaskParams>): string[] {
  const args: string[] = [];
  if (params.name !== undefined) {
    args.push(`--name=${params.name}`);
  }
  if (params.due !== undefined) {
    args.push(`--due=${params.due.trim()}`);
  }
  if (params.priority !== undefined) {
    args.push(`--priority=${params.priority}`);
  }
  if (params.status !== undefined) {
    args.push(`--status=${params.status}`);
  }
  if (params.notes !== undefined) {
    args.push(`--notes=${params.notes}`);
  }
  if (params.project !== undefined) {
    args.push(`--project=${params.project}`);
  }
  if (params.duration_minutes !== undefined) {
    args.push(`--duration=${params.duration_minutes}`);
  }
  return args;
}

/**
 * Changes fields of one task and reports each field that moved.
 *
 * @param run The runner bound to the workspace.
 * @param params The task and the new values.
 * @returns What changed.
 */
export async function updateTask(run: BrainRunner, params: UpdateTaskParams): Promise<string> {
  const fields = _setArgs(params);
  if (fields.length === 0) {
    throw new Error(
      "Give at least one field to change: name, due, priority, status, notes, project, or duration_minutes.",
    );
  }
  // "--" so a model-supplied id such as "--no-count" stays a positional.
  const result = await run(["tasks", "set", "--json", ...fields, "--", params.id.trim()]);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  const report = parseSetReport(result.stdout);
  if (report === undefined) {
    return `brain applied the update to ${params.id.trim()} but its reply was unreadable. Check with tasks_list before retrying.`;
  }
  const changes =
    report.changed.length === 0
      ? "nothing changed"
      : report.changed
          .map((change) => {
            return `${change.field} ${change.from === "" ? "(empty)" : change.from} -> ${change.to === "" ? "(empty)" : change.to}`;
          })
          .join(", ");
  return `Updated ${report.task_id} ${report.task_name}: ${changes}. Now ${formatDue(report.due)}.`;
}

/**
 * Marks tasks or habits done, one at a time.
 *
 * @param run The runner bound to the workspace.
 * @param params The ids.
 * @returns One confirmation line per id.
 */
export async function completeTasks(
  run: BrainRunner,
  params: CompleteTasksParams,
): Promise<string> {
  const lines: string[] = [];
  const done: string[] = [];
  for (const raw of params.ids) {
    const id = raw.trim();
    const result = await run(["tasks", "complete", "--", id]);
    if (result.code !== 0) {
      const already = done.length === 0 ? "" : ` Already completed: ${done.join(", ")}.`;
      throw new Error(`Could not complete ${id}: ${describeFailure(result)}.${already}`);
    }
    done.push(id);
    const report = reportText(result);
    lines.push(report === "" ? `Completed ${id}` : report);
  }
  return lines.join("\n");
}

/**
 * Pushes a task's due date later. brain resolves the target and applies its
 * own defer rules.
 *
 * @param run The runner bound to the workspace.
 * @param params The task and where to move it.
 * @returns brain's report.
 */
export async function deferTask(run: BrainRunner, params: DeferTaskParams): Promise<string> {
  const id = params.id.trim();
  const to = params.to.trim();
  const result = await run(["tasks", "defer", "--", id, to]);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  const report = reportText(result);
  if (report === "") {
    return `Deferred ${id}. brain printed no report, so check the new date with tasks_list.`;
  }
  const moved = /due_date:\s*\S+\s*(?:\u2192|->)\s*(\d{4}-\d{2}-\d{2})/.exec(report);
  return moved?.[1] === undefined ? report : `${report}\nNow ${formatDue(moved[1])}.`;
}

/**
 * Forgives the two mistakes small models make with `tasks_add`: an upper-case
 * priority, and a single task sent without its array.
 *
 * @param args The raw tool arguments.
 * @returns Arguments for the schema to validate.
 */
export function prepareAddArguments(args: unknown): unknown {
  if (typeof args !== "object" || args === null || Array.isArray(args)) {
    return args;
  }
  const record = args as Record<string, unknown>;
  const tasks = Array.isArray(record["tasks"])
    ? record["tasks"]
    : "name" in record
      ? [record]
      : undefined;
  if (tasks === undefined) {
    return args;
  }
  return {
    tasks: tasks.map((task) => {
      return normalizeFields(task, { priority: normalizePriority });
    }),
  };
}

/**
 * Forgives upper-case and spaced spellings on `task_update`.
 *
 * @param args The raw tool arguments.
 * @returns Arguments for the schema to validate.
 */
export function prepareUpdateArguments(args: unknown): unknown {
  return normalizeFields(args, { priority: normalizePriority, status: normalizeStatus });
}
