"""Offline tests for all-pairs case selection in the live matrices."""
from __future__ import annotations

import pathlib
import sys
import unittest
from itertools import combinations, product

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from evidence import A03_CHANNELS, A03_SCENARIOS, FRONTENDS, expected_case_keys  # noqa: E402
from m2_cases import AXES, expected_m2_keys  # noqa: E402
from pairs import all_pairs  # noqa: E402

A03_AXES = (FRONTENDS, A03_CHANNELS, A03_SCENARIOS)


def uncovered(axes: tuple[tuple[str, ...], ...], cases: list[tuple[str, ...]]) -> set[object]:
    """Every pair of values from two different axes that no case combines."""
    missing: set[object] = set()
    for left, right in combinations(range(len(axes)), 2):
        wanted = set(product(axes[left], axes[right]))
        missing |= {(left, right, pair) for pair in wanted - {(c[left], c[right]) for c in cases}}
    return missing


def split(keys: list[str]) -> list[tuple[str, ...]]:
    return [tuple(key.split(":")[1:]) for key in keys]


class AllPairsTests(unittest.TestCase):
    def test_every_live_row_combines_every_pair_of_its_values(self) -> None:
        rows = {row: (axes, split(expected_m2_keys([row]))) for row, axes in AXES.items()}
        rows["A03"] = (A03_AXES, split(expected_case_keys(("A03",))))
        for row, (axes, cases) in rows.items():
            with self.subTest(row=row):
                self.assertEqual(uncovered(axes, cases), set())
                self.assertEqual(len(set(cases)), len(cases))

    def test_three_axes_need_only_the_product_of_the_two_longest(self) -> None:
        sizes = {row: len(expected_m2_keys([row])) for row in ("P01", "P02", "P11")}
        self.assertEqual(sizes, {"P01": 9, "P02": 12, "P11": 6})
        self.assertEqual(len(expected_case_keys(("A03",))), 12)

    def test_one_or_two_axes_keep_every_combination(self) -> None:
        self.assertEqual(all_pairs((("a", "b"),)), [("a",), ("b",)])
        self.assertEqual(len(all_pairs((("a", "b"), ("x", "y", "z")))), 6)

    def test_more_axes_are_refused_rather_than_left_uncovered(self) -> None:
        with self.assertRaises(ValueError):
            all_pairs((("a",), ("b",), ("c",), ("d",)))


if __name__ == "__main__":
    unittest.main()
