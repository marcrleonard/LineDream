"""The scipy.ndimage and skimage.measure calls the renderers make, with the same signatures (for the arguments
they use) and the same results.

With numba (natively), these are scipy and scikit-image themselves. Where numba is missing and the kernels'
WebAssembly module loaded (the browser), they run there instead (kernels/src/raster.rs), so the page needn't
download and import scipy and scikit-image at all: they are about 23 MB, and importing them took seconds. If the
module isn't there, scipy and scikit-image are used after all.

    gaussian_filter(input, sigma, mode="reflect", truncate=4.0)
    uniform_filter1d(input, size, axis=-1, mode="reflect")
    maximum_filter1d(input, size, axis=-1, mode="reflect")
    zoom(input, zoom, order=1)                            # order 0 or 1; mode="constant" as scipy's default
    map_coordinates(input, coordinates, order=1, mode="nearest")      # 2-D input, order 0 or 1
    find_contours(image, level)
"""
import os

import numpy as np

import fastpaths

# LINEDREAM_RASTER=scipy keeps scipy and scikit-image even with the WebAssembly kernels (for comparisons).
USE_WASM = fastpaths.BACKEND.startswith("wasm") and os.environ.get("LINEDREAM_RASTER") != "scipy"

if USE_WASM:
	import wasmkernels as _wk
	BACKEND = "wasm"
else:
	from scipy import ndimage as _ndi
	from skimage import measure as _measure
	BACKEND = "scipy"

_MODES = {"nearest": 0, "reflect": 1, "mirror": 2, "constant": 3, "wrap": 4}


def _mode(mode):
	if mode not in _MODES:
		raise ValueError(f"raster: mode {mode!r} is not supported")
	return _MODES[mode]


def _f64(a):
	return np.ascontiguousarray(a, dtype=np.float64)


def _cast(t, dtype):
	'''Filter results in the input's dtype, as scipy's C code stores them (a plain C cast).'''
	if dtype == np.float64:
		return t
	return t.astype(dtype)


def _lines(fn, a, axis, extra, args):
	'''Runs line kernel `fn` along `axis` of `a`: fn(data, lines, len, line_stride, elem_stride,
	*args(*extra_pointers), out). Returns float64 of a's shape.'''
	a = np.asarray(a)
	if a.ndim > 2:
		return np.moveaxis(_lines(fn, np.moveaxis(a, axis, -1).reshape(-1, a.shape[axis]), 1, extra, args)
			.reshape(np.moveaxis(a, axis, -1).shape), -1, axis)
	data = _f64(a)
	axis = axis % max(a.ndim, 1)
	if a.ndim < 2:
		lay = (1, data.size, data.size, 1)
	elif axis == 1:
		lay = (a.shape[0], a.shape[1], a.shape[1], 1)
	else:
		lay = (a.shape[1], a.shape[0], 1, a.shape[1])
	ptrs = _wk._S.pack([data, *extra], [data.nbytes])
	_wk._call(fn, ptrs[0], *lay, *args(*ptrs[1:-1]), ptrs[-1])
	return _wk._S.get(ptrs[-1], np.float64, data.size).reshape(a.shape)


def _gaussian_kernel1d(sigma, radius):
	# scipy.ndimage._filters._gaussian_kernel1d, order 0
	sigma2 = sigma * sigma
	x = np.arange(-radius, radius + 1)
	phi_x = np.exp(-0.5 / sigma2 * x ** 2)
	return phi_x / phi_x.sum()


def _gauss_weights(sigma, truncate):
	if not sigma > 1e-15:
		return None
	lw = int(truncate * float(sigma) + 0.5)
	return _f64(_gaussian_kernel1d(sigma, lw)[::-1])


def gaussian_filter(input, sigma, mode="reflect", truncate=4.0):
	if not USE_WASM:
		return _ndi.gaussian_filter(input, sigma, mode=mode, truncate=truncate)
	input = np.asarray(input)
	dtype, m, w = input.dtype, _mode(mode), _gauss_weights(sigma, truncate)
	if w is None:
		return input.copy()
	if input.ndim == 2 and dtype in (np.float64, np.float32):
		h, wd = input.shape
		data = _f64(input)
		pd, pw, po = _wk._S.pack([data, w], [data.nbytes])
		_wk._call("gaussian_filter2d", pd, h, wd, pw, w.size, pw, w.size, m, 0.0, int(dtype == np.float32), po)
		return _cast(_wk._S.get(po, np.float64, data.size).reshape(input.shape), dtype)
	out = input
	for axis in range(input.ndim):  # one pass per axis, stored in the input's dtype between passes as scipy does
		out = _cast(_lines("correlate1d", out, axis, [w], lambda pw: (pw, w.size, m, 0.0)), dtype)
	return out


def uniform_filter1d(input, size, axis=-1, mode="reflect"):
	if not USE_WASM:
		return _ndi.uniform_filter1d(input, size, axis=axis, mode=mode)
	input = np.asarray(input)
	return _cast(_lines("uniform_filter1d", input, axis, [], lambda: (int(size), _mode(mode), 0.0)), input.dtype)


def maximum_filter1d(input, size, axis=-1, mode="reflect"):
	if not USE_WASM:
		return _ndi.maximum_filter1d(input, size, axis=axis, mode=mode)
	input = np.asarray(input)
	return _cast(_lines("min_or_max_filter1d", input, axis, [], lambda: (int(size), _mode(mode), 0.0, 0)), input.dtype)


def _interp_cast(t, dtype):
	'''Interpolation results in the input's dtype: scipy rounds half away from zero into integer types.'''
	if dtype.kind in "iu":
		return np.where(t > 0, t + 0.5, t - 0.5).astype(dtype)
	return _cast(t, dtype)


def zoom(input, zoom, order=1, mode="constant"):
	if not USE_WASM:
		return _ndi.zoom(input, zoom, order=order, mode=mode)
	input = np.asarray(input)
	if input.ndim != 2 or order not in (0, 1):
		raise ValueError("raster.zoom: only 2-D input and order 0 or 1")
	zooms = [zoom, zoom] if np.isscalar(zoom) else list(zoom)
	oshape = tuple(int(round(ii * jj)) for ii, jj in zip(input.shape, zooms))
	if all(z == 1 for z in zooms):
		return input.copy()
	div, num = np.array(oshape) - 1, np.array(input.shape) - 1
	z = np.divide(num, div, out=np.ones_like(input.shape, dtype=np.float64), where=div != 0)
	data = _f64(input)
	pd, po = _wk._S.pack([data], [8 * oshape[0] * oshape[1]])
	_wk._call("zoom", pd, input.shape[0], input.shape[1], oshape[0], oshape[1], float(z[0]), float(z[1]),
		int(order), _mode(mode), 0.0, po)
	return _interp_cast(_wk._S.get(po, np.float64, oshape[0] * oshape[1]).reshape(oshape), input.dtype)


def map_coordinates(input, coordinates, order=1, mode="nearest"):
	if not USE_WASM:
		return _ndi.map_coordinates(input, coordinates, order=order, mode=mode)
	input = np.asarray(input)
	if input.ndim != 2 or order not in (0, 1):
		raise ValueError("raster.map_coordinates: only 2-D input and order 0 or 1")
	rows, cols = (np.asarray(c) for c in coordinates)
	shape = rows.shape
	coords = np.empty((2, rows.size))
	coords[0], coords[1] = rows.reshape(-1), cols.reshape(-1)
	n = rows.size
	pd = _wk._R.put(input)  # vista samples the same few buffers again and again
	pc, po = _wk._S.pack([coords], [8 * n])
	_wk._call("map_coordinates", pd, input.shape[0], input.shape[1], pc, n, int(order), _mode(mode), 0.0, po)
	return _interp_cast(_wk._S.get(po, np.float64, n).reshape(shape), input.dtype)


def find_contours(image, level):
	if not USE_WASM:
		return _measure.find_contours(image, level)
	image = np.asarray(image)
	if image.shape[0] < 2 or image.shape[1] < 2:
		raise ValueError("Input array must be at least 2x2.")
	data = _f64(image)
	pd, = _wk._S.pack([data], [])
	_wk._call("find_contours", pd, image.shape[0], image.shape[1], float(level), 0)
	return _wk._lines()
