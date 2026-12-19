"""Checks py/raster.py's WebAssembly versions against scipy and scikit-image: results must be bit-identical.

    pip install numpy scipy scikit-image wasmtime pytest
    pytest browser/terrain/kernels/test_raster.py
"""
import os
import sys

import numpy as np
import pytest

os.environ["LINEDREAM_NO_NUMBA"] = "1"
os.environ.pop("LINEDREAM_NO_WASM", None)
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "py"))

import raster  # noqa: E402

ndimage = pytest.importorskip("scipy.ndimage")
measure = pytest.importorskip("skimage.measure")
pytestmark = pytest.mark.skipif(not raster.USE_WASM, reason="the WebAssembly kernels didn't load (pip install wasmtime)")

RNG = np.random.default_rng(3)


def same(a, b):
	a, b = np.asarray(a), np.asarray(b)
	assert a.dtype == b.dtype and a.shape == b.shape
	assert np.array_equal(a, b, equal_nan=True), f"max diff {np.nanmax(np.abs(a.astype(float) - b.astype(float)))}"


def fields():
	yield RNG.standard_normal((37, 53))
	yield RNG.standard_normal((64, 64)).astype(np.float32)
	yield np.cumsum(RNG.standard_normal((50, 41)), axis=0)
	f = RNG.standard_normal((30, 30))
	f[3, 4] = np.nan
	yield f


@pytest.mark.parametrize("mode", ["reflect", "wrap", "nearest", "mirror", "constant"])
@pytest.mark.parametrize("sigma", [0.7, 1.0, 1.5, 1.8, 2, 6.0, 40.0])
def test_gaussian_filter(mode, sigma):
	for f in fields():
		same(raster.gaussian_filter(f, sigma, mode=mode), ndimage.gaussian_filter(f, sigma, mode=mode))


@pytest.mark.parametrize("size", [1, 2, 5, 7, 12])
def test_line_filters(size):
	for f in [*fields(), RNG.standard_normal(200), np.where(RNG.random(90) < 0.3, -np.inf, RNG.random(90))]:
		for axis in range(f.ndim):
			same(raster.uniform_filter1d(f, size, axis=axis), ndimage.uniform_filter1d(f, size, axis=axis))
			same(raster.maximum_filter1d(f, size, axis=axis), ndimage.maximum_filter1d(f, size, axis=axis))


@pytest.mark.parametrize("order", [0, 1])
def test_zoom(order):
	for f in fields():
		for z in [0.5, 0.37, 1.7, 2.0, 450 / 37, 300 / 53]:
			same(raster.zoom(f, z, order=order), ndimage.zoom(f, z, order=order))


@pytest.mark.parametrize("order", [0, 1])
@pytest.mark.parametrize("mode", ["nearest", "reflect", "mirror", "constant", "wrap"])
def test_map_coordinates(order, mode):
	for f in [*fields(), RNG.integers(0, 4, (20, 25))]:
		h, w = f.shape
		rows = np.concatenate([RNG.uniform(-2 * h, 3 * h, 3000), np.arange(-h, 2 * h, 0.5), [0, h - 1, -1e-16, h - 1 + 1e-13]])
		cols = np.concatenate([RNG.uniform(-2 * w, 3 * w, 3000), np.linspace(-w, 2 * w, 3 * h * 2), [w - 1, 0, w - 1, -0.5]])
		same(raster.map_coordinates(f, [rows, cols], order=order, mode=mode),
			ndimage.map_coordinates(f, [rows, cols], order=order, mode=mode))
	f = RNG.standard_normal((40, 40))
	yy, xx = np.mgrid[0:40, 0:40].astype(np.float64)
	coords = [yy + RNG.standard_normal((40, 40)) * 9, xx + RNG.standard_normal((40, 40)) * 9]
	same(raster.map_coordinates(f, coords, order=1, mode=mode), ndimage.map_coordinates(f, coords, order=1, mode=mode))


def test_find_contours():
	cases = [*fields(), ndimage.gaussian_filter(RNG.standard_normal((120, 90)), 3)]
	q = np.zeros((9, 9))  # exact-level vertices and saddles
	q[2:5, 2:5] = 1
	q[5, 5] = 1
	q[4, 6] = 0.5
	cases.append(q)
	for f in cases:
		for level in [0.0, 0.5, float(np.nanmean(f)), 0.1]:
			a, b = raster.find_contours(f, level), measure.find_contours(f, level)
			assert len(a) == len(b)
			for x, y in zip(a, b):
				same(x, y)


def test_other_ranks():
	for f in [RNG.standard_normal(300), RNG.standard_normal((6, 17, 11)), RNG.standard_normal((5, 9, 8)).astype(np.float32)]:
		for sigma in [0.8, 2.5]:
			same(raster.gaussian_filter(f, sigma), ndimage.gaussian_filter(f, sigma))
		for axis in range(f.ndim):
			same(raster.uniform_filter1d(f, 4, axis=axis), ndimage.uniform_filter1d(f, 4, axis=axis))
			same(raster.maximum_filter1d(f, 3, axis=axis), ndimage.maximum_filter1d(f, 3, axis=axis))


@pytest.mark.parametrize("weights", [[0.2, 0.5, 0.3], [1, 0, -1], [0.1, 0.2, 0.3, 0.4], [0.5, -0.25, 0, 0.25, -0.5], [2.0]])
def test_correlate1d_branches(weights):
	# gaussian_filter only reaches the symmetric branch; check the antisymmetric and general ones directly
	w = np.asarray(weights, dtype=np.float64)
	for f in [RNG.standard_normal((23, 31)), RNG.standard_normal(57)]:
		for axis in range(f.ndim):
			for mode in ["reflect", "wrap", "nearest", "mirror", "constant"]:
				got = raster._lines("correlate1d", f, axis, [w], lambda pw: (pw, w.size, raster._mode(mode), 0.0))
				same(got, ndimage.correlate1d(f, w, axis=axis, mode=mode))


def test_extreme_coordinates_stay_in_the_grid():
	# scipy reads out of bounds here (its results are garbage); the module must not trap
	f = RNG.standard_normal((50, 60))
	for v in [np.nan, np.inf, -np.inf, 1e300, -1e300, 1e19]:
		for mode in ["nearest", "reflect", "constant", "mirror", "wrap"]:
			for order in [0, 1]:
				assert raster.map_coordinates(f, [[v, 3.0], [2.0, v]], order=order, mode=mode).shape == (2,)
