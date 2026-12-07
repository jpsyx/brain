import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { defaultRootResolver, rootedRunnerFactory } from "../src/brain/root.ts";
import { createBrainRunner } from "../src/brain/runBrain.ts";
import type { BrainRunner } from "../src/brain/runBrain.ts";
import { TOOL_NAMES } from "../src/tools/names.ts";
import { textResult } from "../src/tools/result.ts";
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
} from "../src/tools/tasks.ts";
import type { AddTasksParams, UpdateTaskParams } from "../src/tools/tasks.ts";

/** What the tasks extension needs from the outside world. */
export type TasksDeps = { createRunner: (cwd: string) => BrainRunner };

/**
 * The task tools. Each one is a typed front for a single `brain tasks`
 * command, so the model never needs the command's syntax or the task file.
 *
 * @param deps How to reach brain.
 * @returns The extension.
 */
export function createTasksExtension(deps: TasksDeps) {
  return (pi: ExtensionAPI): void => {
    pi.registerTool({
      name: TOOL_NAMES.tasksList,
      label: "List tasks",
      description:
        "List tasks. Each task starts with its id in brackets, then priority, categories, name, and due date.",
      parameters: listTasksSchema,
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await listTasks(deps.createRunner(ctx.cwd), params));
      },
    });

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
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await addTasks(deps.createRunner(ctx.cwd), params));
      },
    });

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
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await updateTask(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.taskComplete,
      label: "Complete tasks",
      description:
        "Mark one or more tasks or habits done by id. Look the id up with tasks_list first when you only have a name.",
      parameters: completeTasksSchema,
      executionMode: "sequential",
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await completeTasks(deps.createRunner(ctx.cwd), params));
      },
    });

    pi.registerTool({
      name: TOOL_NAMES.taskDefer,
      label: "Defer a task",
      description:
        "Push a task's due date later because it slipped. brain may apply a defer penalty and reports it. For a plain correction of the date, use task_update.",
      parameters: deferTaskSchema,
      executionMode: "sequential",
      async execute(_toolCallId, params, _signal, _onUpdate, ctx) {
        return textResult(await deferTask(deps.createRunner(ctx.cwd), params));
      },
    });
  };
}

export default createTasksExtension({
  createRunner: rootedRunnerFactory({
    resolveRoot: defaultRootResolver,
    create: (root) => {
      return createBrainRunner({ cwd: root });
    },
  }),
});
