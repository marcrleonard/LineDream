#!/usr/bin/env python3
"""The Python twin of rattle/examples/bench: bench.py OUTPUT.svg"""
import math
import sys
from LineDream import Canvas, Circle, CircleMath, Group, Line, Text

PARAGRAPH = "Generative art for pen plotters, with every shape owning its style and transformations."

Canvas.width = 1000
Canvas.height = 1000
for i in range(2000):
    points = [(j * 10.0, i * 0.5 + 20 * math.sin(j * 10.0 / 50 + i / 10)) for j in range(100)]
    Line(points).rotate(i * 0.18)
dots = Group(label="dots")
items = []
for k in range(5000):
    dx, dy = CircleMath.distance_to_coords(k * 7.0, k / 10)
    items.append(Circle(500 + dx, 500 + dy, 2))
dots.extend(items)
for t in range(100):
    Text(PARAGRAPH, 10.0 * t, 9.0 * t, width=300, font_size=12)
Canvas.save(sys.argv[1] if len(sys.argv) > 1 else "bench.svg")
