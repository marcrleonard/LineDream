#!/usr/bin/env python3
"""Compares two SVG files line by line, reading numbers as floats.

    compare_svg.py EXPECTED.svg ACTUAL.svg [--tolerance 1e-9]

Numbers match when they are within the relative tolerance, so Python's "120.0" matches Rattle's "120", and
a last-digit difference from a sin or cos doesn't count. Everything else has to be identical.
"""
import argparse
import math
import re
import sys

NUMBER = re.compile(r'-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?')


def split(line):
    parts = NUMBER.split(line.strip())
    numbers = [float(n) for n in NUMBER.findall(line.strip())]
    return parts, numbers


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('expected')
    parser.add_argument('actual')
    parser.add_argument('--tolerance', type=float, default=1e-9)
    args = parser.parse_args()

    expected = open(args.expected).read().splitlines()
    actual = open(args.actual).read().splitlines()
    failures = 0
    if len(expected) != len(actual):
        print(f'{len(expected)} lines expected, {len(actual)} found')
        failures += 1
    worst = 0.0
    for index, (e, a) in enumerate(zip(expected, actual), start=1):
        (e_parts, e_numbers), (a_parts, a_numbers) = split(e), split(a)
        same = e_parts == a_parts and len(e_numbers) == len(a_numbers)
        if same:
            for x, y in zip(e_numbers, a_numbers):
                error = abs(x - y) / max(1.0, abs(x))
                worst = max(worst, error)
                if not math.isclose(x, y, rel_tol=args.tolerance, abs_tol=args.tolerance):
                    same = False
        if not same:
            failures += 1
            if failures <= 10:
                print(f'line {index}:\n  expected {e.strip()}\n  actual   {a.strip()}')
    print(f'{len(expected)} lines, {failures} differ, largest relative difference {worst:.3g}')
    return 1 if failures else 0


if __name__ == '__main__':
    sys.exit(main())
