"""Facade registering modular genuine M2 PTY drivers for rows P01 through P09."""
from __future__ import annotations

if __package__:
    from . import (
        m2_p01_views as _p01,  # noqa: F401
        m2_p02_startup as _p02,  # noqa: F401
        m2_p03_bulk as _p03,  # noqa: F401
        m2_p04_reserve as _p04,  # noqa: F401
        m2_p05_history as _p05,  # noqa: F401
        m2_p06_mixed as _p06,  # noqa: F401
        m2_p07_queue as _p07,  # noqa: F401
        m2_p08_failure as _p08,  # noqa: F401
        m2_skills as _p09,  # noqa: F401
    )
    from .m2_common import (
        CTRL_B, CTRL_L, CTRL_M_KITTY, CTRL_N, CTRL_P, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_T, CTRL_X,
        LEGACY_CR,
    )
else:
    import m2_p01_views as _p01  # noqa: F401
    import m2_p02_startup as _p02  # noqa: F401
    import m2_p03_bulk as _p03  # noqa: F401
    import m2_p04_reserve as _p04  # noqa: F401
    import m2_p05_history as _p05  # noqa: F401
    import m2_p06_mixed as _p06  # noqa: F401
    import m2_p07_queue as _p07  # noqa: F401
    import m2_p08_failure as _p08  # noqa: F401
    import m2_skills as _p09  # noqa: F401
    from m2_common import (
        CTRL_B, CTRL_L, CTRL_M_KITTY, CTRL_N, CTRL_P, CTRL_Q, CTRL_SHIFT_M_KITTY, CTRL_T, CTRL_X,
        LEGACY_CR,
    )

__all__ = [
    "CTRL_B", "CTRL_L", "CTRL_M_KITTY", "CTRL_N", "CTRL_P", "CTRL_Q", "CTRL_SHIFT_M_KITTY",
    "CTRL_T", "CTRL_X", "LEGACY_CR",
]
