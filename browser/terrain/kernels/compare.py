"""Renders the same synthetic terrain with each fastpaths backend and reports time per kernel.

    python compare.py BACKEND OUT_DIR [QUALITY]

BACKEND is numba, wasm or python (no numba, no wasm: what the browser ran before). Run it once per backend,
then `python compare.py diff OUT_DIR` compares the SVGs. Runs in Pyodide too (see bench_pyodide.mjs), where
BACKEND is whatever the environment offers.
"""
import json
import os
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
PY = os.path.join(HERE, "..", "py")


def dem(n=513, seed=7):
	'''Deterministic fBm ridges, so every backend sees the same ground.'''
	import numpy as np
	rng = np.random.default_rng(seed)
	z = np.zeros((n, n))
	for octave in range(7):
		k = 2 ** (octave + 1) + 1
		coarse = rng.standard_normal((k, k))
		idx = np.linspace(0, k - 1, n)
		i0 = np.minimum(idx.astype(int), k - 2)
		f = idx - i0
		rows = coarse[i0] * (1 - f)[:, None] + coarse[i0 + 1] * f[:, None]
		z += (rows[:, i0] * (1 - f) + rows[:, i0 + 1] * f) / 1.9 ** octave
	z = 1 - np.abs(z)  # ridged
	return (z - z.min()) / (z.max() - z.min()) * 1800.0


def run(out_dir, quality="full"):
	sys.path.insert(0, PY)
	import fastpaths as fp
	import raster
	import terrain_app

	times = {}
	for name in ("gbuffer_march", "visible", "cast_shadow", "flow_all", "visible_ortho", "flow_ortho", "simplify"):
		f = getattr(fp, name)

		def timed(*a, _f=f, _n=name, **k):
			t = time.perf_counter()
			r = _f(*a, **k)
			times[_n] = times.get(_n, 0.0) + time.perf_counter() - t
			return r
		setattr(fp, name, timed)
	for name in ("gaussian_filter", "zoom", "map_coordinates", "uniform_filter1d", "maximum_filter1d", "find_contours"):
		f = getattr(raster, name)

		def timed(*a, _f=f, _n=name, **k):
			t = time.perf_counter()
			r = _f(*a, **k)
			times[_n] = times.get(_n, 0.0) + time.perf_counter() - t
			return r
		setattr(raster, name, timed)

	g = dem()
	terrain_app.set_dem(g.astype("float32"), g.shape[0], 12000.0)
	report = {"backend": fp.BACKEND, "raster": raster.BACKEND}
	renders = [
		("vista-flow", "vista", {"tone": "flow"}),
		("vista-screen", "vista", {"tone": "screen"}),
		("strata-flow", "strata", {"paths": "flow"}),
		("strata-scan", "strata", {"paths": "scan"}),
		("strata-contour-warp", "strata", {"paths": "contour", "warp": 0.04, "flow_noise": 0.3}),
		("strata-flow-noise", "strata", {"paths": "flow", "flow_noise": 0.5, "highpass": 6}),
	]
	os.makedirs(out_dir, exist_ok=True)
	for label, mode, params in renders:
		times.clear()
		out = json.loads(terrain_app.render(mode, json.dumps(params), quality))
		with open(os.path.join(out_dir, f"{label}.svg"), "w") as fh:
			fh.write(out["svg"])
		report[label] = {"seconds": out["seconds"], "strokes": out["strokes"],
			"kernels": {k: round(v, 4) for k, v in sorted(times.items())}}
	return report


def diff(out_dir):
	import re
	import numpy as np
	num = re.compile(r"-?\d+\.?\d*(?:e-?\d+)?")
	backends = sorted(d for d in os.listdir(out_dir) if os.path.isdir(os.path.join(out_dir, d)))
	ref = backends[0]
	for b in backends[1:]:
		for f in sorted(os.listdir(os.path.join(out_dir, ref))):
			a = open(os.path.join(out_dir, ref, f)).read()
			c = open(os.path.join(out_dir, b, f)).read()
			if a == c:
				print(f"{ref} vs {b} {f}: identical")
				continue
			na, nc = num.findall(a), num.findall(c)
			same_len = len(na) == len(nc)
			dev = max((abs(float(x) - float(y)) for x, y in zip(na, nc)), default=0) if same_len else float("nan")
			print(f"{ref} vs {b} {f}: differ; {len(na)} vs {len(nc)} numbers, max abs diff {dev:.3g}, "
				f"{a.count('<path')} vs {c.count('<path')} paths")


if __name__ == "__main__":
	if sys.argv[1] == "diff":
		diff(sys.argv[2])
	else:
		backend = sys.argv[1]
		if backend != "numba":
			os.environ["LINEDREAM_NO_NUMBA"] = "1"
		if backend == "python":
			os.environ["LINEDREAM_NO_WASM"] = "1"
		print(json.dumps(run(os.path.join(sys.argv[2], backend), *(sys.argv[3:4] or ["full"])), indent=1))
