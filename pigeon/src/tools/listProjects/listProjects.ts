import { Type } from "typebox";
import type { Static } from "typebox";
import { describeFailure } from "../../brain/runBrain/runBrain.ts";
import { parseProjectList } from "../../brain/shapes/shapes.ts";
import { stringEnum } from "../stringEnum/stringEnum.ts";
import { isDefined } from "../../utils/isDefined.ts";
import type { ToolInput } from "../toolInput.ts";

/** Mirrors STATUSES in src/project/model.rs. */
const PROJECT_STATUSES = ["not-started", "in-progress", "blocked", "extracting-ips", "done"] as const;

/** The parameters of the `list_projects` tool: an optional status filter. */
export const listProjectsSchema = Type.Object({
  status: Type.Optional(
    stringEnum(PROJECT_STATUSES, {
      description: "Only projects with this status.",
    }),
  ),
});
/** The validated arguments of `list_projects`. */
export type ListProjectsParams = Static<typeof listProjectsSchema>;

/**
 * Lists projects with the counts first, since a count is the usual question.
 *
 * @param options The runner bound to the workspace, and an optional status
 *   filter.
 * @returns The counts line, then one line per project.
 */
export async function listProjects(options: ToolInput<ListProjectsParams>): Promise<string> {
  const { run, params } = options;
  const status = params.status?.trim().toLowerCase() ?? "";
  const args = [
    "project",
    "list",
    "--json",
    status !== "" ? `--status=${status}` : undefined,
  ].filter(isDefined);
  const result = await run(args);
  if (result.code !== 0) {
    throw new Error(describeFailure(result));
  }
  const report = parseProjectList(result.stdout);
  if (report === undefined) {
    throw new Error("The project listing ran, but its reply could not be read. Try again.");
  }
  const byStatus = Object.entries(report.by_status)
    .sort(([left], [right]) => {
      return left.localeCompare(right);
    })
    .map(([name, count]) => {
      return `${count} ${name}`;
    })
    .join(", ");
  const counts = `${report.total} projects, ${report.open} open${byStatus === "" ? "" : ` (${byStatus})`}.`;
  const rows = report.projects.map((project) => {
    return `${project.slug} · ${project.title} · ${project.status} · ${project.priority} · due ${project.due}`;
  });
  return [counts, ...rows].join("\n");
}
