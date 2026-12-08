/** Every tool Pigeon registers. The prompt and the tools both read this. */
export const TOOL_NAMES = {
  tasksList: "list_tasks",
  tasksAdd: "add_tasks",
  taskUpdate: "update_task",
  taskComplete: "complete_task",
  taskDefer: "defer_task",
  notesSearch: "search_notes",
  noteAppend: "append_note",
  projectsList: "list_projects",
} as const;
