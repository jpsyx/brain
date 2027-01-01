"""One live-ownership case: its computer, what it asked, and what it has shown."""
from __future__ import annotations

import contextlib
import dataclasses
import pathlib
import time
import uuid
from typing import Any, Callable, ContextManager, Iterator, Sequence

from isolated import IsolatedContext, verify_outbound_denied_once
from m2_common import ALT_9, build_m2_record, collect_m2_execs
from m2_rx_helpers import count_matching_answers, send_signed_inbound
from m2_state import query_receiver_jobs
from m3_cases import KILLED, REQUIRED_PHASES
from m3_computer import Computer, Gate
from m3_window import Stuck, Window, wait_for
from model import LoopbackModelServer, TurnSpec
from providers import LoopbackProviderServer
from registry import LoopbackNpmRegistry
from runner import M1_API_KEY

SIMULATED = ["local-loopback-model", "local-loopback-provider", "loopback-npm-registry"]


@dataclasses.dataclass(frozen=True)
class Run:
    """What every case of one matrix run shares."""

    brain: pathlib.Path
    older_brain: pathlib.Path
    supported_dir: pathlib.Path
    revision: str
    sha256: str


class Scene:
    def __init__(
        self,
        run: Run,
        case_key: str,
        computer: Computer,
        model: LoopbackModelServer,
        provider: LoopbackProviderServer,
    ) -> None:
        self.run = run
        self.case_key = case_key
        self.row, self.frontend, *rest = case_key.split(":")
        self.channel = rest[0] if rest else "sms"
        self.computer = computer
        self.model = model
        self.provider = provider
        self.simulated = list(SIMULATED)
        self.shown: dict[str, dict[str, Any]] = {}
        self._asked: list[str] = []

    # What a case says.

    def check(self, phase: str, ok: bool, detail: str) -> None:
        """Record a phase, and end the case there when it did not hold."""
        assert phase in REQUIRED_PHASES[self.row], phase
        self.shown[phase] = {"ok": bool(ok), "measured": True, "detail": detail}
        if not ok:
            raise Stuck(f"{phase}: {detail}")

    def wait(self, what: str, ready: Callable[[], Any], seconds: float = 30.0) -> Any:
        def look() -> Any:
            self.computer.look()
            return ready()

        return wait_for(what, look, seconds)

    # What a case does.

    def nonce(self) -> str:
        """A word that the model answers once, with `answer_for(word)`."""
        word = f"m3{self.row.lower()}{uuid.uuid4().hex[:10]}"
        self.model.add_turn(TurnSpec(nonce=word, answer_text=answer_for(word)))
        return word

    def ask(self, window: Window, *, prompt: str | None = None) -> str:
        """One whole turn in the selected tab: asked, answered and on the screen."""
        word = self.nonce()
        window.turn(self.model, word, prompt=prompt and f"{prompt} {word}")
        window.wait_text(answer_for(word), seconds=60.0)
        return word

    def open_saved(
        self, workspace: str, *, prompt: str | None = None, program: pathlib.Path | None = None
    ) -> tuple[Window, str]:
        """Open a TUI and give its Main one turn. Returns Main's conversation too."""
        window = self.computer.open(workspace, program=program)
        self.ask(window, prompt=prompt)
        return window, self.saved_main(window, workspace)

    def saved_main(self, window: Window, workspace: str) -> str:
        def ready() -> str:
            mains = [tab for tab in self.computer.saved(workspace) if tab["role"] == "main"]
            return mains[0]["native_id"] if mains else ""

        return window.wait("Main to be saved", ready)

    def owned(self, window: Window, workspace: str, native_id: str) -> dict[str, Any]:
        """Wait until the record says that this conversation runs in `workspace`.

        Brain adds the start time of the process in a second write, and a
        live guard cannot be checked without it.
        """
        def ready() -> dict[str, Any] | None:
            found = [
                owner for owner in self.computer.owners(workspace)
                if owner["native_id"] == native_id and owner["state"] == "running"
            ]
            return found[0] if len(found) == 1 and found[0]["agent_started"] else None

        return window.wait("the conversation to run", ready)

    def add_tab(self, window: Window, workspace: str) -> str:
        """A new Additional tab with one turn. Returns its conversation."""
        window.command("Start new brain session")
        window.send(ALT_9)
        self.ask(window)

        def ready() -> str:
            tabs = [tab for tab in self.computer.saved(workspace) if tab["role"] == "additional"]
            return tabs[-1]["native_id"] if tabs else ""

        return window.wait("the new tab to be saved", ready)

    def deliver(self, word: str) -> None:
        """Send one signed message to the first workspace, until it is a job there."""
        jobs = next(iter(self.computer.workspaces.values())).state_db
        before = len(query_receiver_jobs(jobs))
        attempts = iter(range(60))

        def became_a_job() -> bool:
            port = self.computer.port()
            if port is None:
                return False
            code = send_signed_inbound(
                port,
                channel=self.channel,
                provider=self.provider,
                msg_id=f"{word}{next(attempts)}",
                body_text=f"Reply concisely to {word}",
            )
            if code not in (200, 202):
                return False
            # An email that nobody accepts is answered with 200 too.
            with contextlib.suppress(Stuck):
                return wait_for("the job", lambda: len(query_receiver_jobs(jobs)) > before, 3.0)
            return False

        self.wait("the message to become a job", became_a_job)

    def answers(self, word: str) -> int:
        return count_matching_answers(self.provider, self.channel, answer_for(word))

    @contextlib.contextmanager
    def gate(self, passes: int = 0) -> Iterator[Gate]:
        gate = Gate(passes)
        try:
            yield gate
        finally:
            gate.close()

    # What a case leaves.

    def record(self, started: float, reason: str) -> dict[str, Any]:
        end = self.computer.finish()
        windows = self.computer.windows
        execs: list[dict[str, object]] = []
        sessions = 0
        for window in windows:
            found, count = collect_m2_execs(
                self.frontend,
                window.runs,
                probe_env=self.computer.env,
                session_role="killed" if window.killed else "session",
            )
            execs += found[1:] if execs else found  # One probe is enough.
            sessions += 0 if window.killed else count
        delivered = sum(self.answers(word) for word in self.model.matched_nonce_order())
        ended_well = end["windows_closed"] and all(
            window.killed or not any(run.timed_out for run in window.runs) for window in windows
        )
        ownership = end["ownership"]
        owned_well = ownership == {
            "owners_left": 0,
            "agents_left": 0,
            "server_ended": True,
            "tuis_killed": KILLED.get(self.row, 0),
        }
        return build_m2_record(
            case_key=self.case_key,
            revision=self.run.revision,
            binary_sha=self.run.sha256,
            started=started,
            ok=not reason and owned_well,
            subchecks=self.shown,
            execs=execs,
            session_execs=sessions,
            frames_observed=sum(window.frames for window in windows),
            max_seq=max((window.last_seq for window in windows), default=0),
            geometry_checked=False,
            trust_unchanged=end["trust_unchanged"],
            child_exited=ended_well,
            sessions_released=end["released"],
            reason=reason or f"left behind: {ownership}",
            real_components=["brain-binary", f"installed-{self.frontend}-binary", "m2-screen-vt100"],
            simulated_components=self.simulated,
            ready_launch_count=len(self.computer.ready),
            terminal_deliveries=delivered,
            is_receiver=delivered > 0,
            outbound_denied_verified=verify_outbound_denied_once()
            and all(run.loopback_only for window in windows for run in window.runs),
            unauthorized_network=self.model.metrics().unauthorized_requests > 0
            or self.provider.metrics().unauthorized_requests > 0,
            required_phases=REQUIRED_PHASES,
        ) | {"ownership_evidence": ownership}


def answer_for(word: str) -> str:
    return f"answer-{word}"


def no_settings(_context: IsolatedContext, _run: Run, _frontend: str) -> ContextManager[dict[str, Any]]:
    return contextlib.nullcontext({})


def play_case(
    run: Run,
    case_key: str,
    play: Callable[[Scene], None],
    *,
    names: Sequence[str] = ("brain", "family"),
    receivers: bool = False,
    settled: bool = True,
    settings: Callable[[IsolatedContext, Run, str], ContextManager[dict[str, Any]]] = no_settings,
) -> dict[str, Any]:
    """Run one case on its own computer. Whatever happens, there is a record."""
    started = time.monotonic()
    frontend = case_key.split(":")[1]
    with (
        LoopbackModelServer([], api_key=M1_API_KEY) as model,
        LoopbackProviderServer() as provider,
        LoopbackNpmRegistry(mode="fast_404") as registry,
        IsolatedContext.create(registry_url=registry.base_url) as context,
        settings(context, run, frontend) as extra,
    ):
        computer = Computer(
            context,
            frontend=frontend,
            brain=run.brain,
            supported_dir=run.supported_dir,
            model=model,
            provider=provider,
            registry=registry,
            names=names,
            receivers=receivers,
            settings=extra,
        )
        scene = Scene(run, case_key, computer, model, provider)
        reason = ""
        try:
            if settled:
                computer.settle()
            play(scene)
        except Exception as error:  # noqa: BLE001
            reason = f"{type(error).__name__}: {error}"
        return scene.record(started, reason)
