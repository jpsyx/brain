"""Isolated filesystem, environment, and loopback-only network context for M1 fixtures."""
from __future__ import annotations

import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import urllib.parse
from dataclasses import dataclass
from typing import Mapping, Sequence

LOOPBACK_HOSTS = frozenset({"127.0.0.1", "localhost", "::1"})
_OUTBOUND_LOCK = threading.Lock()
_OUTBOUND_VERIFIED: bool | None = None


def verify_outbound_denied_once() -> bool:
    """Confirm macOS sandbox-exec denies non-loopback egress with EPERM/EACCES (cached once)."""
    global _OUTBOUND_VERIFIED
    with _OUTBOUND_LOCK:
        if _OUTBOUND_VERIFIED is not None:
            return _OUTBOUND_VERIFIED
        probe = (
            "import errno, socket, sys\n"
            "try:\n"
            "    with socket.create_connection(('.'.join(('192', '0', '2', '1')), 443), timeout=1.0):\n"
            "        sys.exit(2)\n"
            "except OSError as exc:\n"
            "    sys.exit(0 if exc.errno in (errno.EPERM, errno.EACCES) else 3)\n"
        )
        try:
            exec_path, exec_args = wrap_loopback_only(sys.executable, ["-B", "-c", probe])
            proc = subprocess.run(
                [str(exec_path), *exec_args],
                stdin=subprocess.DEVNULL,
                capture_output=True,
                timeout=5.0,
                check=False,
            )
            _OUTBOUND_VERIFIED = proc.returncode == 0
        except (OSError, RuntimeError, subprocess.TimeoutExpired):
            _OUTBOUND_VERIFIED = False
        return _OUTBOUND_VERIFIED

LOOPBACK_ONLY_SEATBELT_PROFILE = (
    "(version 1)"
    "(allow default)"
    "(deny network-outbound)"
    '(allow network-outbound (remote ip "localhost:*"))'
    "(allow network-outbound (remote unix-socket))"
)


def validate_loopback_url(url: str) -> str:
    """Validate that a URL targets loopback only; raise ValueError otherwise."""
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme not in ("http", "https"):
        raise ValueError(f"unsupported scheme for loopback endpoint: {parsed.scheme!r}")
    host = (parsed.hostname or "").lower()
    if host not in LOOPBACK_HOSTS:
        raise ValueError(f"non-loopback endpoint rejected: {host!r}")
    return url


def allocate_loopback_port() -> int:
    """Reserve and return an available ephemeral TCP port on 127.0.0.1."""
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def build_tool_path(extra_dirs: Sequence[pathlib.Path | str] = ()) -> str:
    """Assemble an explicit tool PATH without inheriting ambient directories."""
    candidates: list[str] = []
    seen: set[str] = set()

    def _add(entry: pathlib.Path | str) -> None:
        raw = str(entry)
        if not raw:
            return
        resolved = os.path.realpath(raw) if os.path.exists(raw) else raw
        if resolved not in seen and os.path.isdir(resolved):
            seen.add(resolved)
            candidates.append(resolved)

    for entry in extra_dirs:
        _add(entry)
    _add(pathlib.Path(sys.executable).resolve().parent)
    for standard in ("/usr/bin", "/bin", "/usr/sbin", "/sbin"):
        _add(standard)
    return os.pathsep.join(candidates)


def build_child_path(
    *,
    prepend_dirs: Sequence[pathlib.Path | str] = (),
    base_path: str | None = None,
    include_supported: bool = True,
    exclude_dirs: Sequence[pathlib.Path | str] = (),
) -> str:
    """Assemble a per-child PATH preserving Node/system tools without mutating global PATH."""
    excluded: set[str] = set()
    for entry in exclude_dirs:
        raw = str(entry).strip()
        if raw:
            excluded.add(os.path.realpath(raw) if os.path.exists(raw) else raw)
            excluded.add(raw)

    ordered: list[str] = []
    seen: set[str] = set()

    def _add(entry: pathlib.Path | str) -> None:
        raw = str(entry).strip()
        if not raw:
            return
        resolved = os.path.realpath(raw) if os.path.exists(raw) else raw
        if raw in excluded or resolved in excluded:
            return
        if resolved not in seen and os.path.isdir(resolved):
            seen.add(resolved)
            ordered.append(resolved)

    if include_supported:
        try:
            if __package__:
                from .runner import current_supported_dir
            else:
                from runner import current_supported_dir
            sup_dir = current_supported_dir()
            if sup_dir is not None:
                _add(sup_dir)
        except ImportError:
            pass

    for entry in prepend_dirs:
        _add(entry)

    raw_base = base_path if base_path is not None else os.environ.get("PATH", "/usr/bin:/bin")
    for entry in raw_base.split(os.pathsep):
        _add(entry)

    for standard in ("/usr/bin", "/bin", "/usr/sbin", "/sbin"):
        _add(standard)
    return os.pathsep.join(ordered)


def resolve_ambient_binary(
    name: str,
    *,
    exclude_dirs: Sequence[pathlib.Path | str] = (),
    base_path: str | None = None,
) -> pathlib.Path:
    """Resolve the ambient host binary strictly excluding any supported-tool override dirs."""
    ambient_path = build_child_path(
        base_path=base_path,
        include_supported=False,
        exclude_dirs=exclude_dirs,
    )
    found = shutil.which(name, path=ambient_path)
    if not found:
        raise FileNotFoundError(f"ambient binary `{name}` not found on filtered PATH")
    return pathlib.Path(found)


def resolve_tool_on_path(name: str, tool_path: str) -> pathlib.Path | None:
    """Resolve an executable strictly against an explicit PATH."""
    found = shutil.which(name, path=tool_path)
    return pathlib.Path(os.path.realpath(found)) if found else None


def wrap_loopback_only(
    executable: pathlib.Path | str,
    args: Sequence[str],
) -> tuple[pathlib.Path, list[str]]:
    """Wrap a command in the platform loopback-only network deny sandbox."""
    if sys.platform == "darwin":
        sandbox = pathlib.Path("/usr/bin/sandbox-exec")
        if not sandbox.is_file():
            raise RuntimeError("macOS sandbox-exec is required for loopback-only enforcement")
        return sandbox, ["-p", LOOPBACK_ONLY_SEATBELT_PROFILE, str(executable), *args]
    raise RuntimeError(
        f"loopback-only network deny sandbox is unsupported on platform {sys.platform!r}"
    )


@dataclass
class IsolatedContext:
    """Disposable workspace, XDG roots, and clean child environment."""

    temp_dir: tempfile.TemporaryDirectory[str]
    base: pathlib.Path
    root: pathlib.Path
    home: pathlib.Path
    xdg_config_home: pathlib.Path
    xdg_data_home: pathlib.Path
    xdg_cache_home: pathlib.Path
    xdg_state_home: pathlib.Path
    tmp_dir: pathlib.Path
    registry_url: str | None
    env: dict[str, str]

    @classmethod
    def create(
        cls,
        *,
        extra_path_dirs: Sequence[pathlib.Path | str] = (),
        registry_url: str | None = None,
        extra_env: Mapping[str, str] | None = None,
    ) -> IsolatedContext:
        if registry_url is not None:
            validate_loopback_url(registry_url)

        temp_dir = tempfile.TemporaryDirectory(prefix="brain-m1-")
        base = pathlib.Path(os.path.realpath(temp_dir.name))
        os.chmod(base, 0o700)

        root = base / "workspace"
        home = base / "home"
        xdg_config_home = home / ".config"
        xdg_data_home = home / ".local" / "share"
        xdg_cache_home = home / ".cache"
        xdg_state_home = home / ".local" / "state"
        tmp_dir = base / "tmp"

        for directory in (
            root,
            home,
            xdg_config_home,
            xdg_data_home,
            xdg_cache_home,
            xdg_state_home,
            tmp_dir,
        ):
            directory.mkdir(mode=0o700, parents=True, exist_ok=True)

        eff_extra_dirs: list[pathlib.Path | str] = list(extra_path_dirs)
        try:
            if __package__:
                from .runner import current_supported_dir
            else:
                from runner import current_supported_dir
            sup_dir = current_supported_dir()
            if sup_dir is not None:
                eff_extra_dirs.insert(0, sup_dir)
        except ImportError:
            pass

        env: dict[str, str] = {
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(xdg_config_home),
            "XDG_DATA_HOME": str(xdg_data_home),
            "XDG_CACHE_HOME": str(xdg_cache_home),
            "XDG_STATE_HOME": str(xdg_state_home),
            "TMPDIR": str(tmp_dir),
            "TMP": str(tmp_dir),
            "TEMP": str(tmp_dir),
            "PATH": build_tool_path(eff_extra_dirs),
            "TERM": "xterm-256color",
            "LANG": "C.UTF-8",
            "LC_ALL": "C.UTF-8",
        }
        if registry_url is not None:
            env["npm_config_registry"] = registry_url
            env["NPM_CONFIG_REGISTRY"] = registry_url
        if extra_env:
            for key, value in extra_env.items():
                env[key] = value

        return cls(
            temp_dir=temp_dir,
            base=base,
            root=root,
            home=home,
            xdg_config_home=xdg_config_home,
            xdg_data_home=xdg_data_home,
            xdg_cache_home=xdg_cache_home,
            xdg_state_home=xdg_state_home,
            tmp_dir=tmp_dir,
            registry_url=registry_url,
            env=env,
        )

    def close(self) -> None:
        try:
            self.temp_dir.cleanup()
        except OSError:
            import time

            time.sleep(0.15)
            shutil.rmtree(self.temp_dir.name, ignore_errors=True)

    def __enter__(self) -> IsolatedContext:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()
