/** Every tool Pigeon registers. The prompt and the tools both read this. */
export const TOOL_NAMES = {
  tasksList: "tasks_list",
  tasksAdd: "tasks_add",
  taskUpdate: "task_update",
  taskComplete: "task_complete",
  taskDefer: "task_defer",
  notesSearch: "notes_search",
  noteAppend: "note_append",
  projectsList: "projects_list",
} as const;
