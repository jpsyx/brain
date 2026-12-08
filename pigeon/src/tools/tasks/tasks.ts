import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure, reportText } from "../../brain/runBrain/runBrain.ts";
import { parseAddReport, parseSetReport } from "../../brain/shapes/shapes.ts";
import { capLines, compactListing, formatDue } from "../format/format.ts";
import { normalizeFields, normalizePriority, normalizeStatus } from "../normalize/normalize.ts";
import { stringEnum } from "../stringEnum/stringEnum.ts";
import { isDefined } from "../../utils/isDefined.ts";
import type { ToolInput } from "../toolInput.ts";

const PRIORITIES = ["p0", "p1", "p2", "p3", "p4"] as const;
const VIEWS = ["today", "past_due", "week", "mit", "all", "backlog", "habits"] as const;
const STATUSES = ["not_started", "in_progress", "waiting", "backlog"] as const;

/** A task listing longer than this is cut, with advice to narrow it. */
const MAX_LIST_LINES = 60;

const DATE_HELP =
  'The date as the person said it: "tomorrow", "friday", "next friday", "in 2 weeks", or YYYY-MM-DD.';

/** The parameters of the `list_tasks` tool: which view, and what to search. */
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
/** The validated arguments of `list_tasks`. */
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
/** One task the model asks `add_tasks` to create. */
export type NewTask = Static<typeof newTaskSchema>;

/** The parameters of the `add_tasks` tool: the tasks to create. */
export const addTasksSchema = Type.Object({
  tasks: Type.Array(newTaskSchema, { minItems: 1 }),
});
/** The validated arguments of `add_tasks`. */
export type AddTasksParams = Static<typeof addTasksSchema>;

/** The parameters of the `update_task` tool: a task and its new values. */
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
/** The validated arguments of `update_task`. */
export type UpdateTaskParams = Static<typeof updateTaskSchema>;

/** The parameters of the `complete_task` tool: the ids to mark done. */
export const completeTasksSchema = Type.Object({
  ids: Type.Array(Type.String(), { minItems: 1, description: "Task ids such as T12. Habits use H ids." }),
});
/** The validated arguments of `complete_task`. */
export type CompleteTasksParams = Static<typeof completeTasksSchema>;

/** The parameters of the `defer_task` tool: a task and its new due date. */
export const deferTaskSchema = Type.Object({
  id: Type.String({ description: "A task id such as T12, or a unique part of its name." }),
  to: Type.String({
    description: `${DATE_HELP} Or +Nd for N days after its current due date.`,
  }),
});
/** The validated arguments of `defer_task`. */
export type DeferTaskParams = Static<typeof deferTaskSchema>;

/**
 * Lists tasks as brain prints them, compacted. Backs the `list_tasks` tool
 * that `createTasksExtension` registers; the model receives the listing.
 *
 * @param options The runner bound to the workspace, and the view and search
 *   words.
 * @returns The listing for the model.
 */
export async function listTasks(options: ToolInput<ListTasksParams>): Promise<string> {
  const { run, params } = options;
  const search = params.search?.trim() ?? "";
  const args = [
    "tasks",
    params.view ?? "all",
    "--no-tui",
    search !== "" ? `--search=${search}` : undefined,
  ].filter(isDefined);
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
  const due = task.due?.trim() ?? "";
  return [
    "tasks",
    "add",
    `--name=${task.name}`,
    `--priority=${task.priority}`,
    `--type=${types.join("|")}`,
    "--json",
    due !== "" ? `--due=${due}` : undefined,
    task.hard_deadline === true ? "--hard-deadline" : undefined,
    task.duration_minutes !== undefined ? `--duration=${task.duration_minutes}` : undefined,
    task.notes !== undefined && task.notes !== "" ? `--notes=${task.notes}` : undefined,
    task.project !== undefined && task.project !== "" ? `--project=${task.project}` : undefined,
  ].filter(isDefined);
}

/**
 * Adds tasks one at a time. When one fails, the error names the tasks already
 * added, so the model does not add them again on its retry. Backs the
 * `add_tasks` tool that `createTasksExtension` registers.
 *
 * @param options The runner bound to the workspace, and the tasks to add.
 * @returns One line per task added.
 */
export async function addTasks(options: ToolInput<AddTasksParams>): Promise<string> {
  const { run, params } = options;
  const addArgLists = params.tasks.map(_addArgs);
  const lines: string[] = [];
  const added: string[] = [];
  for (const [index, task] of params.tasks.entries()) {
    const result = await run(addArgLists[index] ?? []);
    const report = result.code === 0 ? parseAddReport(result.stdout) : undefined;
    if (report === undefined && result.code === 0) {
      // brain created the task; an error here would make the model retry and
      // duplicate it.
      added.push(task.name);
      lines.push(
        `brain added "${task.name}" but its reply was unreadable. Check with list_tasks before retrying.`,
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
  return [
    params.name !== undefined ? `--name=${params.name}` : undefined,
    params.due !== undefined ? `--due=${params.due.trim()}` : undefined,
    params.priority !== undefined ? `--priority=${params.priority}` : undefined,
    params.status !== undefined ? `--status=${params.status}` : undefined,
    params.notes !== undefined ? `--notes=${params.notes}` : undefined,
    params.project !== undefined ? `--project=${params.project}` : undefined,
    params.duration_minutes !== undefined ? `--duration=${params.duration_minutes}` : undefined,
  ].filter(isDefined);
}

/**
 * Changes fields of one task and reports each field that moved. Backs the
 * `update_task` tool that `createTasksExtension` registers.
 *
 * @param options The runner bound to the workspace, and the task and the new
 *   values.
 * @returns What changed.
 */
export async function updateTask(options: ToolInput<UpdateTaskParams>): Promise<string> {
  const { run, params } = options;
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
    return `brain applied the update to ${params.id.trim()} but its reply was unreadable. Check with list_tasks before retrying.`;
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
 * Marks tasks or habits done, one at a time. Backs the `complete_task` tool
 * that `createTasksExtension` registers.
 *
 * @param options The runner bound to the workspace, and the ids.
 * @returns One confirmation line per id.
 */
export async function completeTasks(options: ToolInput<CompleteTasksParams>): Promise<string> {
  const { run, params } = options;
  const lines: string[] = [];
  const done: string[] = [];
  for (const rawId of params.ids) {
    const id = rawId.trim();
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
 * own defer rules. Backs the `defer_task` tool that `createTasksExtension`
 * registers.
 *
 * @param options The runner bound to the workspace, and the task and where to
 *   move it.
 * @returns brain's report.
 */
export async function deferTask(options: ToolInput<DeferTaskParams>): Promise<string> {
  const { run, params } = options;
  const id = params.id.trim();
  const to = params.to.trim();
  const result = await run(["tasks", "defer", "--", id, to]);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  const report = reportText(result);
  if (report === "") {
    return `Deferred ${id}. brain printed no report, so check the new date with list_tasks.`;
  }
  const moved = /due_date:\s*\S+\s*(?:\u2192|->)\s*(\d{4}-\d{2}-\d{2})/.exec(report);
  return moved?.[1] === undefined ? report : `${report}\nNow ${formatDue(moved[1])}.`;
}

/**
 * Forgives the two mistakes small models make with `add_tasks`: an upper-case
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
      return normalizeFields({ value: task, normalizers: { priority: normalizePriority } });
    }),
  };
}

/**
 * Forgives upper-case and spaced spellings on `update_task`.
 *
 * @param args The raw tool arguments.
 * @returns Arguments for the schema to validate.
 */
export function prepareUpdateArguments(args: unknown): unknown {
  return normalizeFields({
    value: args,
    normalizers: { priority: normalizePriority, status: normalizeStatus },
  });
}
