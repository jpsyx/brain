"""All-pairs case selection for rows with three axes.

A live case costs a minute or more, and the axes of a row are nearly
independent, so a fault shows up in some pair of values, not only in one exact
triple. Combining every pair at least once takes the product of the two longest
axes. The truth tables behind these rows have their own exhaustive unit tests.
"""
from __future__ import annotations

from itertools import product

Axes = tuple[tuple[str, ...], ...]


def all_pairs(axes: Axes) -> list[tuple[str, ...]]:
    """Cases in product order that combine every two values of different axes.

    The shortest axis takes the value at the sum of the other two positions,
    wrapped around. Along either other axis that sum runs through every value,
    so each of its values meets each value of the shortest axis.
    """
    if len(axes) < 3:
        return list(product(*axes))
    if len(axes) > 3:
        raise ValueError(f"all_pairs covers at most three axes, got {len(axes)}")
    # The last of the shortest axes, so the frontends stay fully combined.
    shortest = min(range(3), key=lambda axis: (len(axes[axis]), -axis))
    return [
        tuple(values[at] for values, at in zip(axes, position, strict=True))
        for position in product(*(range(len(values)) for values in axes))
        if position[shortest] == (sum(position) - position[shortest]) % len(axes[shortest])
    ]
