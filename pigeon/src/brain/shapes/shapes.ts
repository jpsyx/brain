/** The task counts and categories inside `brain stats --json`. */
export type TaskStats = {
  open: number;
  due_today: number;
  overdue: number;
  mit: number;
  waiting: number;
  backlog: number;
  types: string[];
};

/** `brain stats --json`. */
export type StatsReport = {
  workspace: string;
  date: string;
  tasks: TaskStats;
  habits: { due_today: number; done_today: number };
  projects: { open: number; by_status: Record<string, number> };
  inbox: { capture_items: number; scratch_lines: number };
};

/**
 * One hit of `brain search --json`. A null line is a match on the path only.
 */
export type SearchHit = {
  path: string;
  line: number | null;
  text: string | null;
  bucket: string;
};

/** `brain search --json`. */
export type SearchReport = {
  query: string;
  total: number;
  truncated: boolean;
  hits: SearchHit[];
};

/** One project of `brain project list --json`. */
export type ProjectRow = {
  slug: string;
  title: string;
  status: string;
  priority: string;
  due: string;
  archived: boolean;
};

/** `brain project list --json`. */
export type ProjectListReport = {
  total: number;
  open: number;
  by_status: Record<string, number>;
  projects: ProjectRow[];
};

/** One task created by `brain tasks add --json`. */
export type CreatedTask = { id: string; name: string; kind: string; due: string | null };

/** `brain tasks add --json`. */
export type AddReport = {
  created: CreatedTask[];
};

/** `brain tasks set --json`. */
export type SetReport = {
  task_id: string;
  task_name: string;
  changed: { field: string; from: string; to: string }[];
  due: string | null;
};

type Json = Record<string, unknown>;

function _object(value: unknown): Json | undefined {
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Json)
    : undefined;
}

function _parse(text: string): Json | undefined {
  try {
    return _object(JSON.parse(text));
  } catch {
    return undefined;
  }
}

function _number(value: unknown): number {
  return typeof value === "number" ? value : 0;
}

function _string(value: unknown): string {
  return typeof value === "string" ? value : "";
}

function _counts(value: unknown): Record<string, number> {
  return Object.fromEntries(
    Object.entries(_object(value) ?? {}).map(([key, count]) => {
      return [key, _number(count)];
    }),
  );
}

/**
 * Reads a stats report. Returns undefined when the text is not one, so a
 * caller can carry on without facts.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseStats(text: string): StatsReport | undefined {
  // tasks.types is the sentinel: only a real stats report carries it.
  // StatsReport omits `notes` and SetReport omits `kind` on purpose (no tool
  // needs them yet).
  const root = _parse(text);
  const tasks = _object(root?.["tasks"]);
  if (root === undefined || tasks === undefined || !Array.isArray(tasks["types"])) {
    return undefined;
  }
  const habits = _object(root["habits"]) ?? {};
  const projects = _object(root["projects"]) ?? {};
  const inbox = _object(root["inbox"]) ?? {};
  return {
    workspace: _string(root["workspace"]),
    date: _string(root["date"]),
    tasks: {
      open: _number(tasks["open"]),
      due_today: _number(tasks["due_today"]),
      overdue: _number(tasks["overdue"]),
      mit: _number(tasks["mit"]),
      waiting: _number(tasks["waiting"]),
      backlog: _number(tasks["backlog"]),
      types: tasks["types"].filter((type): type is string => {
        return typeof type === "string";
      }),
    },
    habits: {
      due_today: _number(habits["due_today"]),
      done_today: _number(habits["done_today"]),
    },
    projects: {
      open: _number(projects["open"]),
      by_status: _counts(projects["by_status"]),
    },
    inbox: {
      capture_items: _number(inbox["capture_items"]),
      scratch_lines: _number(inbox["scratch_lines"]),
    },
  };
}

/**
 * Reads a search report for `searchNotes`, which turns its hits into lines
 * for the model.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseSearchReport(text: string): SearchReport | undefined {
  const root = _parse(text);
  if (root === undefined || !Array.isArray(root["hits"])) {
    return undefined;
  }
  const hits = root["hits"].flatMap((raw): SearchHit[] => {
    const hit = _object(raw);
    if (hit === undefined || typeof hit["path"] !== "string") {
      return [];
    }
    return [
      {
        path: hit["path"],
        line: typeof hit["line"] === "number" ? hit["line"] : null,
        text: typeof hit["text"] === "string" ? hit["text"] : null,
        bucket: _string(hit["bucket"]),
      },
    ];
  });
  return {
    query: _string(root["query"]),
    total: typeof root["total"] === "number" ? root["total"] : hits.length,
    truncated: root["truncated"] === true,
    hits,
  };
}

/**
 * Reads a project list for `listProjects`, which prints the counts and one
 * line per project.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseProjectList(text: string): ProjectListReport | undefined {
  const root = _parse(text);
  if (root === undefined || !Array.isArray(root["projects"])) {
    return undefined;
  }
  const projects = root["projects"].flatMap((raw): ProjectRow[] => {
    const project = _object(raw);
    if (project === undefined || typeof project["slug"] !== "string") {
      return [];
    }
    return [
      {
        slug: project["slug"],
        title: _string(project["title"]),
        status: _string(project["status"]),
        priority: _string(project["priority"]),
        due: _string(project["due"]),
        archived: project["archived"] === true,
      },
    ];
  });
  return {
    total: typeof root["total"] === "number" ? root["total"] : projects.length,
    open: _number(root["open"]),
    by_status: _counts(root["by_status"]),
    projects,
  };
}

/**
 * Reads the reply of `tasks add --json` for `addTasks`, which tells the model
 * each new task's id.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseAddReport(text: string): AddReport | undefined {
  const root = _parse(text);
  if (root === undefined || !Array.isArray(root["created"])) {
    return undefined;
  }
  return {
    created: root["created"].flatMap((raw) => {
      const row = _object(raw);
      if (row === undefined || typeof row["id"] !== "string") {
        return [];
      }
      return [
        {
          id: row["id"],
          name: _string(row["name"]),
          kind: _string(row["kind"]),
          due: typeof row["due"] === "string" && row["due"] !== "" ? row["due"] : null,
        },
      ];
    }),
  };
}

/**
 * Reads the reply of `tasks set --json` for `updateTask`, which tells the
 * model which fields moved.
 *
 * @param text brain's stdout.
 * @returns The report, or undefined.
 */
export function parseSetReport(text: string): SetReport | undefined {
  const root = _parse(text);
  if (root === undefined || typeof root["task_id"] !== "string") {
    return undefined;
  }
  const changed = Array.isArray(root["changed"]) ? root["changed"] : [];
  return {
    task_id: root["task_id"],
    task_name: _string(root["task_name"]),
    changed: changed.flatMap((raw) => {
      const change = _object(raw);
      if (change === undefined || typeof change["field"] !== "string") {
        return [];
      }
      return [
        {
          field: change["field"],
          from: _string(change["from"]),
          to: _string(change["to"]),
        },
      ];
    }),
    due: typeof root["due"] === "string" && root["due"] !== "" ? root["due"] : null,
  };
}
