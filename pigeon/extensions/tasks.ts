import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRunnerFactory } from "../src/brain/root/root.ts";
import type { BrainRunner } from "../src/brain/runBrain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import { textResult } from "../src/tools/textResult.ts";
import {
  addTasks,
  addTasksSchema,
  completeTasks,
  completeTasksSchema,
  deferTask,
  deferTaskSchema,
  listTasks,
  listTasksSchema,
  prepareAddArguments,
  prepareUpdateArguments,
  updateTask,
  updateTaskSchema,
} from "../src/tools/tasks/tasks.ts";
import type { AddTasksParams, UpdateTaskParams } from "../src/tools/tasks/tasks.ts";

/** What the tasks extension needs from the outside world. */
export type TasksDeps = { createRunner: (cwd: string) => BrainRunner };

function _registerListTasks(pi: ExtensionAPI, deps: TasksDeps): void {
  pi.registerTool({
    name: TOOL_NAMES.tasksList,
    label: "List tasks",
    description:
      "List tasks. Each task starts with its id in brackets, then priority, categories, name, and due date.",
    parameters: listTasksSchema,
    execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
      return textResult(await listTasks({ run: deps.createRunner(ctx.cwd), params }));
    },
  });
}

function _registerAddTasks(pi: ExtensionAPI, deps: TasksDeps): void {
  pi.registerTool({
    name: TOOL_NAMES.tasksAdd,
    label: "Add tasks",
    description:
      "Add one or more tasks in a single call. Returns each new task's id and the date it landed on.",
    parameters: addTasksSchema,
    executionMode: "sequential",
    prepareArguments: (args) => {
      return prepareAddArguments(args) as AddTasksParams;
    },
    execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
      return textResult(await addTasks({ run: deps.createRunner(ctx.cwd), params }));
    },
  });
}

function _registerUpdateTask(pi: ExtensionAPI, deps: TasksDeps): void {
  pi.registerTool({
    name: TOOL_NAMES.taskUpdate,
    label: "Update a task",
    description:
      "Change fields of one task: name, due, priority, status, notes, project, or duration. Changing the due date here carries no defer penalty.",
    parameters: updateTaskSchema,
    executionMode: "sequential",
    prepareArguments: (args) => {
      return prepareUpdateArguments(args) as UpdateTaskParams;
    },
    execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
      return textResult(await updateTask({ run: deps.createRunner(ctx.cwd), params }));
    },
  });
}

function _registerCompleteTasks(pi: ExtensionAPI, deps: TasksDeps): void {
  pi.registerTool({
    name: TOOL_NAMES.taskComplete,
    label: "Complete tasks",
    description:
      "Mark one or more tasks or habits done by id. Look the id up with list_tasks first when you only have a name.",
    parameters: completeTasksSchema,
    executionMode: "sequential",
    execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
      return textResult(await completeTasks({ run: deps.createRunner(ctx.cwd), params }));
    },
  });
}

function _registerDeferTask(pi: ExtensionAPI, deps: TasksDeps): void {
  pi.registerTool({
    name: TOOL_NAMES.taskDefer,
    label: "Defer a task",
    description:
      "Push a task's due date later because it slipped. brain may apply a defer penalty and reports it. For a plain correction of the date, use update_task.",
    parameters: deferTaskSchema,
    executionMode: "sequential",
    execute: async (_toolCallId, params, _signal, _onUpdate, ctx) => {
      return textResult(await deferTask({ run: deps.createRunner(ctx.cwd), params }));
    },
  });
}

/**
 * The task tools. Each one is a typed front for a single `brain tasks`
 * command, so the model never needs the command's syntax or the task file.
 *
 * @param deps How to reach brain.
 * @returns The extension.
 */
export function createTasksExtension(deps: TasksDeps) {
  return (pi: ExtensionAPI): void => {
    _registerListTasks(pi, deps);
    _registerAddTasks(pi, deps);
    _registerUpdateTask(pi, deps);
    _registerCompleteTasks(pi, deps);
    _registerDeferTask(pi, deps);
  };
}

/** The tasks extension wired to the real brain binary and workspace root. */
export default createTasksExtension({
  createRunner: defaultRunnerFactory,
});
