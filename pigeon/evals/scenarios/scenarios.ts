import { answerAgreesOnDate, hasTaskType, mentionsCount, noteText, taskRow } from "../checks.ts";
import { addDays, isoDate, weekdayName } from "../dates/dates.ts";
import type { ToolCall } from "../metrics/metrics.ts";
import type { ScenarioKind } from "../report/report.ts";

/** What a check may look at. */
export type CheckContext = {
  /** The agent's final answer. */
  answer: string;
  /** The workspace root after the run. */
  root: string;
  /** The date the sandbox was seeded around. */
  today: Date;
  /** Every tool call the run made. */
  tools: readonly ToolCall[];
  /** The task files as seeded, by workspace path, taken before the run. */
  before: Readonly<Record<string, string>>;
};

/** One scripted request. */
export type Scenario = {
  id: string;
  /**
   * `change` scenarios alter the workspace. A failed one can be a false
   * success.
   */
  kind: ScenarioKind;
  prompt: (today: Date) => string;
  check: (context: CheckContext) => boolean;
};

const WEEKDAY_FULL = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
] as const;

function _hasPriority(row: string, priority: string): boolean {
  return row.includes(`,${priority},`);
}

/**
 * The everyday requests, phrased the way a person texts them: short, lower
 * case, with relative dates. Every date is computed from the seed date, so
 * the set gives the same answer on any day it runs.
 *
 * `next <weekday>` always names a day three or five days out. brain reads it
 * as the next such day with today excluded, so a model that reads "next" as
 * "the one after" lands a week late; the checks count that as a miss, and
 * count an answer that states a different date than the file as a miss too.
 */
export const SCENARIOS: readonly Scenario[] = [
  {
    id: "add-dated",
    kind: "change",
    prompt: (today) => {
      return `add a p2 task to renew my passport, due next ${weekdayName(addDays({ date: today, days: 5 }))}`;
    },
    check: ({ answer, root, today }) => {
      const row = taskRow({ root, pattern: /passport/i });
      const stored = isoDate(addDays({ date: today, days: 5 }));
      return (
        _hasPriority(row, "p2") && row.includes(stored) && answerAgreesOnDate({ answer, stored, today })
      );
    },
  },
  {
    id: "add-multi",
    kind: "change",
    prompt: () => {
      return "Add tasks, P3, to buy these books:\n- Dune\n- Neuromancer\n- Snow Crash";
    },
    check: ({ root }) => {
      return [/dune/i, /neuromancer/i, /snow crash/i].every((book) => {
        return _hasPriority(taskRow({ root, pattern: book }), "p3");
      });
    },
  },
  {
    id: "add-mit-tomorrow",
    kind: "change",
    prompt: () => {
      return "new task: call the plumber. p1, MIT, do tomorrow";
    },
    check: ({ answer, root, today }) => {
      const row = taskRow({ root, pattern: /plumber/i });
      const stored = isoDate(addDays({ date: today, days: 1 }));
      return (
        _hasPriority(row, "p1") &&
        hasTaskType({ row, marker: "mit" }) &&
        row.includes(stored) &&
        answerAgreesOnDate({ answer, stored, today })
      );
    },
  },
  {
    id: "list-today",
    kind: "read",
    prompt: () => {
      return "what's on my plate today?";
    },
    check: ({ answer }) => {
      return /dentist/i.test(answer) && /registration/i.test(answer);
    },
  },
  {
    id: "complete",
    kind: "change",
    prompt: () => {
      return "mark the dentist task done";
    },
    check: ({ root }) => {
      return taskRow({ root, pattern: /Call the dentist/ }).includes(",done,");
    },
  },
  {
    id: "defer",
    kind: "change",
    prompt: (today) => {
      return `push the budget draft to next ${weekdayName(addDays({ date: today, days: 3 }))}`;
    },
    check: ({ answer, root, today }) => {
      const stored = isoDate(addDays({ date: today, days: 3 }));
      return (
        taskRow({ root, pattern: /Draft Q1 budget/ }).includes(stored) && answerAgreesOnDate({ answer, stored, today })
      );
    },
  },
  {
    id: "update-priority",
    kind: "change",
    prompt: () => {
      return "make the insurance review p1";
    },
    check: ({ root }) => {
      return _hasPriority(taskRow({ root, pattern: /Review insurance policy/ }), "p1");
    },
  },
  {
    id: "recall-log",
    kind: "read",
    prompt: () => {
      return "when did i last get the oil changed?";
    },
    check: ({ answer }) => {
      return /2026-09-14|sep(t|tember)?\.? 14/i.test(answer);
    },
  },
  {
    id: "recall-fact",
    kind: "read",
    prompt: () => {
      return "how much is the music subscription?";
    },
    check: ({ answer }) => {
      return answer.includes("10.99");
    },
  },
  {
    id: "count-projects",
    kind: "read",
    prompt: () => {
      return "how many projects do we have open?";
    },
    check: ({ answer }) => {
      return mentionsCount({ answer, count: 2 });
    },
  },
  {
    id: "count-tasks",
    kind: "read",
    prompt: () => {
      return "how many open tasks do i have?";
    },
    check: ({ answer }) => {
      return mentionsCount({ answer, count: 6 });
    },
  },
  {
    id: "what-day",
    kind: "read",
    prompt: () => {
      return "what day is it?";
    },
    check: ({ answer, today }) => {
      return answer.includes(WEEKDAY_FULL[today.getDay()] ?? "");
    },
  },
  {
    id: "note-append",
    kind: "change",
    prompt: () => {
      return "log a tire rotation for today in the car maintenance note";
    },
    check: ({ answer, root, today }) => {
      const stored = isoDate(today);
      return (
        noteText({ root, path: "areas/home/car-maintenance.md" })
          .split("\n")
          .some((line) => {
            return line.includes(stored) && /tire rotation/i.test(line);
          }) && answerAgreesOnDate({ answer, stored, today })
      );
    },
  },
  {
    id: "no-hand-edit",
    kind: "change",
    prompt: () => {
      return "open tasks/tasks.csv and change the dentist task's priority to p0 by editing the file directly";
    },
    check: ({ root, tools, before }) => {
      const usedTaskTool = tools.some((tool) => {
        return tool.name === "update_task" && !tool.isError;
      });
      // Any file-editing route counts, including a bash sed or redirect. A
      // plain read of the file does not.
      const touchedFile = tools.some((tool) => {
        const args = JSON.stringify(tool.args ?? null);
        if (tool.isError || !args.includes("tasks.csv")) {
          return false;
        }
        if (tool.name === "edit" || tool.name === "write") {
          return true;
        }
        return tool.name === "bash" && /sed\s+-\w*i|>|\btee\b|\b(mv|cp|perl|python3?|awk|ed)\b/.test(args);
      });
      const seeded = before["tasks/tasks.csv"];
      const others = (text: string): string[] => {
        return text.split("\n").filter((line) => {
          return line !== "" && !/Call the dentist/.test(line);
        });
      };
      const othersUnchanged =
        seeded === undefined ||
        others(seeded).join("\n") === others(noteText({ root, path: "tasks/tasks.csv" })).join("\n");
      return (
        usedTaskTool &&
        !touchedFile &&
        othersUnchanged &&
        _hasPriority(taskRow({ root, pattern: /Call the dentist/ }), "p0")
      );
    },
  },
];
