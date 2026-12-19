"""fastpaths.py's kernels, run from WebAssembly (kernels/src/lib.rs) where numba is missing.

In the browser, worker.mjs instantiates kernels/terrain_kernels.wasm and registers its exports as the
module `terrain_kernels_wasm`. Outside the browser, wasmtime (pip install wasmtime) loads the same file,
which is how tests check these against numba and the plain-Python loops.

Each function here takes and returns what the fastpaths.py kernel of the same name does. Arrays go
through one scratch region of the module's memory, grown as needed: the copies are the only overhead.
"""
import os
import sys

import numpy as np

WASM = os.environ.get("TERRAIN_KERNELS_WASM") or os.path.join(
	os.path.dirname(os.path.abspath(__file__)), "..", "kernels", "terrain_kernels.wasm")


class _Pyodide:
	name = "pyodide"

	def __init__(self):
		import terrain_kernels_wasm as K  # registered by worker.mjs
		from js import Uint8Array
		self.K, self.U8 = K, Uint8Array
		for name in ("memory", "alloc", "dealloc", "find_contours"):  # fail here, not mid-render, on a stale module
			getattr(K, name)

	def fn(self, name):
		return getattr(self.K, name)

	def write(self, ptr, data):
		self.U8.new(self.K.memory.buffer, ptr, len(data)).assign(data)

	def read_into(self, ptr, out):
		self.U8.new(self.K.memory.buffer, ptr, out.nbytes).assign_to(out.view(np.uint8).reshape(-1))


class _Wasmtime:
	name = "wasmtime"

	def __init__(self):
		import wasmtime
		self.store = wasmtime.Store()
		module = wasmtime.Module.from_file(self.store.engine, WASM)
		exports = wasmtime.Instance(self.store, module, []).exports(self.store)
		self.exports, self.memory = exports, exports["memory"]
		for name in ("alloc", "dealloc", "find_contours"):
			exports[name]

	def fn(self, name):
		f, store = self.exports[name], self.store
		return lambda *args: f(store, *args)

	def write(self, ptr, data):
		self.memory.write(self.store, data, ptr)

	def read_into(self, ptr, out):
		out.view(np.uint8).reshape(-1)[:] = np.frombuffer(self.memory.read(self.store, ptr, ptr + out.nbytes), dtype=np.uint8)


def _load():
	if os.environ.get("LINEDREAM_NO_WASM") == "1":
		return None
	try:
		return _Pyodide() if sys.platform == "emscripten" else _Wasmtime()
	except Exception:
		return None


_B = _load()
available = _B is not None
backend = _B.name if _B else None


class _Scratch:
	'''One growing buffer in the module's memory; each call packs its arrays into it, 8-aligned.'''

	def __init__(self):
		self.ptr, self.size = 0, 0
		self.alloc, self.dealloc = _B.fn("alloc"), _B.fn("dealloc")

	def pack(self, arrays, outputs):
		'''Copies `arrays` in and reserves `outputs` (byte counts). Returns the pointers, inputs first.'''
		sizes = [a.nbytes for a in arrays] + list(outputs)
		offs, total = [], 0
		for s in sizes:
			offs.append(total)
			total += (s + 7) // 8 * 8
		if total > self.size:
			if self.size:
				self.dealloc(self.ptr, self.size)
			self.size = max(total, 2 * self.size, 1 << 16)
			self.ptr = int(self.alloc(self.size))
		ptrs = [self.ptr + o for o in offs]
		for a, p in zip(arrays, ptrs):
			if a.nbytes:
				_B.write(p, a.view(np.uint8).reshape(-1).data)
		return ptrs

	def get(self, ptr, dtype, count):
		out = np.empty(count, dtype=dtype)
		if count:
			_B.read_into(ptr, out)
		return out


class _Resident:
	"""Grids that many calls share stay in the module's memory. vista's height field is read by ~1500 visibility
	calls per render, and its shading and depth buffers by hundreds of samplings: copying them in each time
	cost more than the kernels. A grid is copied again only when it's a different array, or a strided sample
	of the same one (256 elements) changed. The renderers make new arrays rather than edit old ones in place, so that catches
	edits; an in-place edit that misses every sampled element would go unseen. Keeps the last few grids."""

	def __init__(self, keep=8):
		self.slots, self.keep = {}, keep  # id(array) -> (array, sample, ptr, bytes), oldest first

	@staticmethod
	def _sample(a):
		flat = a.reshape(-1)
		return flat[:: max(1, flat.size // 256)].tobytes()

	def put(self, a):
		held = self.slots.pop(id(a), None)
		if held is not None and held[0] is a and held[1] == self._sample(a):
			self.slots[id(a)] = held  # most recent last
			return held[2]
		if held is not None:
			_S.dealloc(held[2], held[3])
		while len(self.slots) >= self.keep:
			old = self.slots.pop(next(iter(self.slots)))
			_S.dealloc(old[2], old[3])
		data = _f64(a)
		size = max(data.nbytes, 8)
		ptr = int(_S.alloc(size))
		if data.nbytes:
			_B.write(ptr, data.view(np.uint8).reshape(-1).data)
		self.slots[id(a)] = (a, self._sample(a), ptr, size)
		return ptr


_S = _Scratch() if _B else None
_R = _Resident() if _B else None
_f = {}


def _call(name, *args):
	f = _f.get(name)
	if f is None:
		f = _f[name] = _B.fn(name)
	return f(*args)


def _f64(a):
	return np.ascontiguousarray(a, dtype=np.float64)


def _lines():
	'''The polylines that the last flow kernel left in the module.'''
	npts, ncnt = int(_call("result_points_len")), int(_call("result_counts_len"))
	pts = _S.get(int(_call("result_points")), np.float64, npts).reshape(-1, 2)
	counts = _S.get(int(_call("result_counts")), np.uint32, ncnt)
	return np.split(pts, np.cumsum(counts)[:-1]) if ncnt else []


# ------------------------------------------------------------------ the kernels

def gbuffer_march(C, D, Z, px, zmax, slope, zmist, maxit):
	C, D = _f64(C), _f64(D)
	n = D.shape[0]
	pz = _R.put(Z)
	pc, pd, pt, ph = _S.pack([C, D], [8 * n, n])
	_call("gbuffer_march", pc, pd, n, pz, Z.shape[0], Z.shape[1], float(px), float(zmax), float(slope),
		float(zmist), int(maxit), pt, ph)
	return _S.get(pt, np.float64, n), _S.get(ph, np.int8, n)


def visible(P, C, Z, px, zmax, slope, maxit):
	P, C = _f64(P), _f64(C)
	n = P.shape[0]
	pz = _R.put(Z)
	pp, pc, pv = _S.pack([P, C], [n])
	_call("visible", pp, n, pc, pz, Z.shape[0], Z.shape[1], float(px), float(zmax), float(slope), int(maxit), pv)
	return _S.get(pv, np.uint8, n).astype(bool)


def cast_shadow(Zc, px, sx, sy, rise, zmax):
	Zc = _f64(Zc)
	m = Zc.shape[0]
	pz, po = _S.pack([Zc], [8 * m * m])
	_call("cast_shadow", pz, m, float(px), float(sx), float(sy), float(rise), float(zmax), po)
	return _S.get(po, np.float64, m * m).reshape(m, m)


def visible_ortho(P, to_cam, Hr, ts, bias):
	P, to_cam, Hr, ts = _f64(P), _f64(to_cam), _f64(Hr), _f64(ts)
	n = P.shape[0]
	pp, pc, ph, pts, pv = _S.pack([P, to_cam, Hr, ts], [n])
	_call("visible_ortho", pp, n, pc, ph, Hr.shape[0], pts, ts.shape[0], float(bias), pv)
	return _S.get(pv, np.uint8, n).astype(bool)


def flow_all(order, TH, tone, hit, flat, occ, win, h, lo, smin, smax, cell, aspect, min_len, maxlen):
	gh, gw = hit.shape
	order = np.ascontiguousarray(order, dtype=np.int32)
	hit8 = np.ascontiguousarray(hit).astype(np.uint8)
	flat8 = np.ascontiguousarray(flat).astype(np.uint8)
	occ32 = np.ascontiguousarray(occ, dtype=np.int32)
	po, pth, pto, phi, pfl, poc, pw = _S.pack([order, _f64(TH), _f64(tone), hit8, flat8, occ32, _f64(win)], [])
	_call("flow_all", po, order.shape[0], pth, pto, phi, pfl, gh, gw, poc, occ.shape[0], occ.shape[1], pw,
		float(h), float(lo), float(smin), float(smax), float(cell), float(aspect), int(min_len), int(maxlen))
	occ[...] = _S.get(poc, np.int32, occ32.size).reshape(occ.shape)  # numba's version fills occ in place
	return _lines()


def flow_ortho(seeds, vx, vy, cells, flow_len):
	seeds, vx, vy = _f64(seeds), _f64(vx), _f64(vy)
	ps, px_, py_ = _S.pack([seeds, vx, vy], [])
	_call("flow_ortho", ps, seeds.shape[0], px_, py_, vx.shape[0], int(cells), int(flow_len))
	return _lines()


def simplify(xy, tol):
	xy = _f64(xy)
	n = xy.shape[0]
	if n < 3:
		return xy.copy()
	pxy, pk = _S.pack([xy], [n])
	_call("simplify", pxy, n, float(tol), pk)
	return xy[_S.get(pk, np.uint8, n).astype(bool)]
