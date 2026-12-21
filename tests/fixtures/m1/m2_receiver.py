"""Facade registering modular genuine M2 PTY drivers for rows P10 through P16."""
from __future__ import annotations

if __package__:
    from . import (
        m2_p10_focus as _p10,  # noqa: F401
        m2_p11_cancel as _p11,  # noqa: F401
        m2_p12_committed as _p12,  # noqa: F401
        m2_p13_recovery as _p13,  # noqa: F401
        m2_p14_delivery as _p14,  # noqa: F401
        m2_p15_gate as _p15,  # noqa: F401
        m2_p16_supported as _p16,  # noqa: F401
    )
    from .m2_common import atomic_symlink_swap
else:
    import m2_p10_focus as _p10  # noqa: F401
    import m2_p11_cancel as _p11  # noqa: F401
    import m2_p12_committed as _p12  # noqa: F401
    import m2_p13_recovery as _p13  # noqa: F401
    import m2_p14_delivery as _p14  # noqa: F401
    import m2_p15_gate as _p15  # noqa: F401
    import m2_p16_supported as _p16  # noqa: F401
    from m2_common import atomic_symlink_swap

__all__ = ["atomic_symlink_swap"]
