"""Every global a harness function reads must exist, without running the function."""
from __future__ import annotations

import builtins
import dis
import importlib
import pathlib
import types
import unittest

_HERE = pathlib.Path(__file__).resolve().parent


def _code_objects(code: types.CodeType):
    yield code
    for const in code.co_consts:
        if isinstance(const, types.CodeType):
            yield from _code_objects(const)


def _unresolved(module: types.ModuleType) -> set[str]:
    source = pathlib.Path(module.__file__).read_text(encoding="utf-8")
    return {
        instruction.argval
        for code in _code_objects(compile(source, module.__file__, "exec"))
        for instruction in dis.get_instructions(code)
        if instruction.opname == "LOAD_GLOBAL"
        and not hasattr(module, instruction.argval)
        and not hasattr(builtins, instruction.argval)
    }


class HarnessNameTests(unittest.TestCase):
    def test_every_global_read_by_a_harness_module_is_defined(self) -> None:
        missing = {
            path.stem: names
            for path in sorted(_HERE.glob("*.py"))
            if (names := _unresolved(importlib.import_module(path.stem)))
        }
        self.assertEqual(missing, {})
