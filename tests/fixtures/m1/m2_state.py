"""SQLite, workspace-seeding, and child-env provenance helpers shared by M2 drivers."""
from __future__ import annotations

import datetime
import os
import pathlib
import sqlite3
import subprocess
from typing import Any, Sequence

if __package__:
    from .exec_observer import observe_session_exec, probe_case_executable
    from .isolated import build_child_path, wrap_loopback_only
    from .manual import _connect_ro
    from .opencode_workspace import resolve_opencode_binary
    from .runner import _configure_isolated_frontend_home, _resolve_frontend_binary
    from .terminal import ObservedPtyRun
else:
    from exec_observer import observe_session_exec, probe_case_executable
    from isolated import build_child_path, wrap_loopback_only
    from manual import _connect_ro
    from opencode_workspace import resolve_opencode_binary
    from runner import _configure_isolated_frontend_home, _resolve_frontend_binary
    from terminal import ObservedPtyRun

TASKS_HEADER = (
    "task_id,task_name,task_type,status,priority,due_date,hard_deadline,start_date,"
    "assigned_to,see_also,notes,project,energy_level,context,estimated_duration,"
    "blocked_by,defer_count,created_date,completed_date,last_touched,linear_issue"
)
HABITS_HEADER = (
    "task_id,task_name,status,priority,due_date,hard_deadline,assigned_to,see_also,"
    "notes,project,energy_level,context,estimated_duration,ideal_time,"
    "recur_interval,recur_unit,created_date,completed_date,last_touched"
)


def atomic_symlink_swap(stable: pathlib.Path, target: pathlib.Path) -> pathlib.Path:
    """Atomically swap `stable` to point at `target` without mutating global PATH."""
    replacement = stable.with_name(f"{stable.name}.next")
    if replacement.exists() or replacement.is_symlink():
        replacement.unlink()
    replacement.symlink_to(target)
    os.replace(replacement, stable)
    resolved = stable.resolve(strict=True)
    if resolved != target.resolve(strict=True):
        raise RuntimeError(f"symlink swap mismatch: {resolved} != {target.resolve(strict=True)}")
    return resolved


def seed_panel_side_db(state_db: pathlib.Path, side: str) -> None:
    """Persist `meta.panel_side` in SQLite where Brain's TUI builder reads it."""
    state_db.parent.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(state_db)
    try:
        conn.execute("CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        conn.execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('panel_side', ?)", (side,))
        conn.commit()
    finally:
        conn.close()


def seed_tasks_csv(ws: pathlib.Path, count: int = 8) -> None:
    """Write valid Brain `tasks/tasks.csv` + `tasks/habits.csv` with scrollable today tasks."""
    tasks_dir = ws / "tasks"
    tasks_dir.mkdir(parents=True, exist_ok=True)
    today = datetime.date.today().isoformat()
    header_cols = TASKS_HEADER.split(",")
    rows = [TASKS_HEADER]
    for i in range(1, count + 1):
        fields = [
            f"T{i}", f"M2 Fixture Task {i}", "mit", "not_started", "high",
            today, "false", "", "member", "", "", "atlas", "", "", "",
            "", "0", today, "", today, "",
        ]
        assert len(fields) == len(header_cols)
        rows.append(",".join(fields))
    (tasks_dir / "tasks.csv").write_text("\n".join(rows) + "\n", encoding="utf-8")
    (tasks_dir / "habits.csv").write_text(HABITS_HEADER + "\n", encoding="utf-8")


def seed_workspace_notes(ws: pathlib.Path, count: int = 8) -> None:
    """Create searchable markdown notes under PARA folders for Search & Tree scrolling."""
    proj = ws / "projects"
    proj.mkdir(parents=True, exist_ok=True)
    for i in range(1, count + 1):
        (proj / f"m2-note-{i:02d}.md").write_text(
            f"# M2 Note {i}\nSearchable fixture content alpha-{i}.\n",
            encoding="utf-8",
        )


def query_locked_sessions(state_db: pathlib.Path, frontend: str | None = None) -> list[tuple[str, int]]:
    """Return `(agent_session_id, locked_pid)` rows with non-null `locked_pid`."""
    if not state_db.is_file():
        return []
    try:
        conn = _connect_ro(state_db)
        try:
            if frontend:
                rows = conn.execute(
                    "SELECT agent_session_id, locked_pid FROM brain_sessions "
                    "WHERE agent_kind = ? AND locked_pid IS NOT NULL",
                    (frontend,),
                ).fetchall()
            else:
                rows = conn.execute(
                    "SELECT agent_session_id, locked_pid FROM brain_sessions "
                    "WHERE locked_pid IS NOT NULL"
                ).fetchall()
            return [(str(r[0]), int(r[1])) for r in rows]
        finally:
            conn.close()
    except sqlite3.Error:
        return []


def verify_sessions_released(state_db: pathlib.Path, frontend: str | None = None) -> bool:
    """Return True iff zero locked `brain_sessions` rows remain after TUI quit."""
    return len(query_locked_sessions(state_db, frontend)) == 0


def _query_table_dicts(state_db: pathlib.Path, table: str) -> list[dict[str, Any]]:
    if not state_db.is_file():
        return []
    try:
        conn = _connect_ro(state_db)
        try:
            tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()}
            if table not in tables:
                return []
            cols = [r[1] for r in conn.execute(f"PRAGMA table_info({table})").fetchall()]
            rows = conn.execute(f"SELECT * FROM {table} ORDER BY rowid ASC").fetchall()
            return [dict(zip(cols, row)) for row in rows]
        finally:
            conn.close()
    except sqlite3.Error:
        return []


def query_receiver_deliveries(state_db: pathlib.Path) -> list[dict[str, Any]]:
    return _query_table_dicts(state_db, "receiver_deliveries")


def query_receiver_jobs(state_db: pathlib.Path) -> list[dict[str, Any]]:
    return _query_table_dicts(state_db, "receiver_jobs")


def build_m2_child_env(
    ctx_env: dict[str, str],
    *,
    home: pathlib.Path,
    frontend: str,
    supported_dir: pathlib.Path,
    model_srv: Any | None = None,
    npm_reg: Any | None = None,
    include_supported: bool = True,
    extra_prepend: Sequence[pathlib.Path | str] = (),
    extra_vars: dict[str, str] | None = None,
) -> dict[str, str]:
    """Construct exact isolated child env preserving Node & tool resolution without global PATH mutation."""
    oc_bin = resolve_opencode_binary()
    prepend: list[pathlib.Path | str] = list(extra_prepend)
    if include_supported:
        prepend.append(supported_dir)
    prepend.append(oc_bin.parent)
    exclude = () if include_supported else (supported_dir,)
    env = dict(ctx_env)
    env.update(
        {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home / ".config"),
            "XDG_CACHE_HOME": str(home / ".cache"),
            "XDG_DATA_HOME": str(home / ".local" / "share"),
            "XDG_STATE_HOME": str(home / ".local" / "state"),
            "PATH": build_child_path(
                prepend_dirs=prepend,
                include_supported=include_supported,
                exclude_dirs=exclude,
            ),
        }
    )
    if extra_vars:
        env.update(extra_vars)
    if model_srv is not None and npm_reg is not None:
        _configure_isolated_frontend_home(
            frontend=frontend,
            home=home,
            model_srv=model_srv,
            npm_reg=npm_reg,
            env=env,
        )
    return env


def collect_m2_execs(
    frontend: str,
    runs: Sequence[ObservedPtyRun],
    *,
    probe_env: dict[str, str],
    session_role: str = "session",
    tool_override: str | None = None,
    extra_probes: Sequence[dict[str, object]] = (),
) -> tuple[list[dict[str, object]], int]:
    """Build observed_execs strictly from exact child env and live descendant frontend PIDs."""
    tool = tool_override or frontend
    execs: list[dict[str, object]] = list(extra_probes)
    execs.append(probe_case_executable(tool, role="probe", env=probe_env).to_dict())
    seen_pids: set[int] = set()
    session_count = 0
    for run in runs:
        if run.frontend and run.frontend != frontend:
            continue
        run_tool = tool_override or frontend
        for child_pid, child_ppid, _comm in run.frontend_children:
            if child_pid in seen_pids or child_pid <= 0 or child_ppid <= 0:
                continue
            if child_pid == os.getpid() or child_ppid == os.getpid():
                continue
            seen_pids.add(child_pid)
            execs.append(
                observe_session_exec(
                    run_tool,
                    role=session_role,
                    env=run.child_env,
                    pid=child_pid,
                    ppid=child_ppid,
                ).to_dict()
            )
            session_count += 1
    return execs, session_count


def run_doctor_isolated(
    brain_bin: pathlib.Path,
    *,
    cwd: pathlib.Path,
    env: dict[str, str],
    frontend_flag: str | None = None,
    workspace: str = "m1-fixture",
) -> tuple[int, str]:
    """Run `brain [<flag>] -w <workspace> tasks doctor` under loopback-only sandboxing."""
    cmd_args = ["-w", workspace]
    if frontend_flag:
        cmd_args.insert(0, frontend_flag)
    cmd_args.extend(["tasks", "doctor"])
    ex, args = wrap_loopback_only(brain_bin.resolve(), cmd_args)
    proc = subprocess.run(
        [str(ex), *args],
        cwd=cwd,
        env=env,
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=15.0,
        check=False,
    )
    return proc.returncode, (proc.stdout + "\n" + proc.stderr)
