# Terrain kernels in WebAssembly

Rust compiled to WebAssembly for the browser, in two parts:

- **The hot loops of `../py/fastpaths.py`** (`src/lib.rs`). Numba runs these kernels natively, but Pyodide has no
  Numba, so in the browser they ran as numpy (the ray kernels) or as plain Python loops (the streamlines).
- **The scipy and scikit-image functions the renderers call** (`src/raster.rs`): `gaussian_filter`, `zoom`,
  `map_coordinates`, `uniform_filter1d`, `maximum_filter1d` and `find_contours`. With them, the page doesn't load
  scipy or scikit-image at all. They and their dependencies (matplotlib, networkx, pywavelets and more) were 18
  packages: the page now downloads 20 MB instead of 56 MB, and gets to "ready" in under half the time.

LineDream itself is unchanged. The renderers (`vista.py`, `strata.py`) only import `raster` in place of
`scipy.ndimage` and `skimage.measure`.

- `src/lib.rs`: every kernel in fastpaths.py (`gbuffer_march`, `visible`, `cast_shadow`, `flow_all` with `trace`,
  `crowded` and `mark`, `visible_ortho`, `flow_ortho`, `simplify`). Each one does the same steps in the same order
  of operations, with no fast-math, so it matches the plain-Python version. It has a C ABI and no dependencies: the
  caller copies arrays in with `alloc`, passes pointers and sizes, and reads the results back.
- `terrain_kernels.wasm`: the built module, 74 KB. It's committed so the site deploys without Rust. Rebuild it
  with `./build.sh` after changing `src/`. That needs `rustup target add wasm32-unknown-unknown`.
- `src/raster.rs` and `../py/raster.py`: the scipy and scikit-image stand-ins. Each follows scipy 1.18's C code
  (`ni_filters.c`, `ni_interpolation.c`, `ni_support.c`) or scikit-image 0.26's marching squares and contour
  assembly, with the same arithmetic in the same order, so the results are bit-identical, boundary modes
  included. `raster.py` computes the Gaussian weights with numpy exactly as scipy does. With Numba (natively)
  `raster` is scipy and scikit-image themselves; without the WebAssembly module it falls back to them too.
  `test_raster.py` checks every function against scipy and scikit-image, and CI runs it on the committed module.
- `../py/wasmkernels.py`: Python wrappers with fastpaths' signatures. In the browser, `worker.mjs` instantiates
  the module and registers it as `terrain_kernels_wasm`. Natively, `pip install wasmtime` loads the same file.
  `fastpaths.py` picks the backend in this order: Numba, then WebAssembly, then the numpy and plain-Python fallbacks.
  `fastpaths.BACKEND` says which one it chose, and the page shows it under the drawing. Set
  `LINEDREAM_NO_WASM=1` to force the fallbacks.
- `compare.py`: renders a synthetic terrain with one backend and times each kernel. `bench_pyodide.mjs` does the
  same under Pyodide in Node.

## Results

On the page itself (headless Chromium, Pyodide 314.0.7, served from localhost), with the default Grand Tetons
scene at 1024²:

| | Python fallbacks, scipy, scikit-image | WebAssembly kernels, scipy, scikit-image | WebAssembly only (now) |
|---|---|---|---|
| Downloaded | 56 MB, 27 files | 56 MB, 27 files | 20 MB, 9 files |
| Start to "ready" | 9.2–10.2 s | 9.7 s | 3.6–4.1 s |
| Preview | 3.5–3.6 s | 1.2 s | 1.3–1.5 s |
| Full | 10.1–10.4 s | 2.8 s | 2.9–3.2 s |

The stroke counts are the same in every column. Over a real network, the start-up gap is wider, since 36 MB fewer
have to come down. Renders with `raster` take about as long as with scipy: its Gaussian blur is twice as fast as
scipy's in Pyodide, and its contour tracing three times as fast, but each `map_coordinates` call pays about 35 µs
more for crossing into the module, and vista makes hundreds of them.

Per kernel, from `compare.py` under Pyodide in Node, for a full-quality Vista render with form-following strokes:

| kernel | Python fallbacks | WebAssembly | speedup |
|---|---|---|---|
| `flow_all` | 9.98 s | 0.24 s | 42× |
| `visible` | 1.13 s | 0.11 s | 10× |
| `gbuffer_march` | 0.53 s | 0.13 s | 4× |
| `simplify` | 0.22 s | 0.02 s | 10× |
| `cast_shadow` | 0.21 s | 0.14 s | 1.5× |

Most of what's left of a render is the numpy and scipy work in `vista.py` around these kernels.

All six test renders (Vista flow and screen; Strata flow, scan, contours with domain warp, and noisy flow with
high-pass) give the same strokes with every backend: Numba, plain Python, and WebAssembly in both wasmtime and
Pyodide. Coordinates agree to within 1e-10, and in Pyodide the WebAssembly-only SVGs are byte-identical to those
made with the WebAssembly kernels plus scipy, except for Vista's flow strokes. The differences are in the last
digits, because each platform's libm computes sin and cos slightly differently.

```
python compare.py numba OUT; python compare.py python OUT; python compare.py wasm OUT
python compare.py diff OUT
PYODIDE_INDEX_URL=/path/to/pyodide/ node bench_pyodide.mjs wasm OUT     # from browser/, after npm install
PYODIDE_INDEX_URL=/path/to/pyodide/ node bench_pyodide.mjs wasm-scipy OUT   # the kernels, with scipy for raster
```

## Notes

- **Resident grids.** `visible` is called about 1,500 times per render (silhouettes), each time with the same
  8 MB height field, and `map_coordinates` hundreds of times with the same few buffers. `wasmkernels.py` keeps
  the last eight such grids resident in the module's memory. It copies one again only when it gets a different
  array, or when a strided sample of 256 elements of the same array has changed. The renderers make new arrays
  rather than edit old ones in place; an in-place edit that missed every sampled element would go unseen.
  Copying the grid on every call made `visible` no faster than numpy.
- **Out-of-range coordinates.** For huge or infinite coordinates, scipy's `map_coordinates` reads outside the
  array (undefined behaviour, garbage results). `raster` keeps such samples on the grid's edge instead of
  trapping.
- **Single-threaded.** Numba runs the ray kernels across cores with `prange`. Doing the same here would need
  wasm threads, and those need cross-origin isolation headers on the site. Single-threaded WebAssembly already
  makes the kernels a small part of a render.
