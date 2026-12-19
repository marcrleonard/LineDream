# Terrain kernels in WebAssembly

The hot loops of `../py/fastpaths.py`, ported to Rust (`src/lib.rs`) and compiled to WebAssembly for the browser.
Numba runs these kernels natively, but Pyodide has no Numba, so in the browser they ran as numpy (the ray kernels)
or as plain Python loops (the streamlines). LineDream itself and the renderers (`vista.py`, `strata.py`) are
unchanged; only the kernels' backend changes.

- `src/lib.rs`: every kernel in fastpaths.py (`gbuffer_march`, `visible`, `cast_shadow`, `flow_all` with `trace`,
  `crowded` and `mark`, `visible_ortho`, `flow_ortho`, `simplify`). Each one does the same steps in the same order
  of operations, with no fast-math, so it matches the plain-Python version. It has a C ABI and no dependencies: the
  caller copies arrays in with `alloc`, passes pointers and sizes, and reads the results back.
- `terrain_kernels.wasm`: the built module, 43 KB. It's committed so the site deploys without Rust. Rebuild it
  with `./build.sh` after changing `src/`. That needs `rustup target add wasm32-unknown-unknown`.
- `../py/wasmkernels.py`: Python wrappers with fastpaths' signatures. In the browser, `worker.mjs` instantiates
  the module and registers it as `terrain_kernels_wasm`. Natively, `pip install wasmtime` loads the same file.
  `fastpaths.py` picks the backend in this order: Numba, then WebAssembly, then the numpy and plain-Python fallbacks.
  `fastpaths.BACKEND` says which one it chose, and the page shows it under the drawing. Set
  `LINEDREAM_NO_WASM=1` to force the fallbacks.
- `compare.py`: renders a synthetic terrain with one backend and times each kernel. `bench_pyodide.mjs` does the
  same under Pyodide in Node.

## Results

On the page itself (headless Chromium, Pyodide 314.0.7), with the default Grand Tetons scene at 1024²:

| | Python fallbacks | WebAssembly |
|---|---|---|
| Preview | 3.6 s | 1.2 s |
| Full | 10.4 s | 2.8 s |

The stroke counts are the same in both columns.

Per kernel, from `compare.py` under Pyodide in Node, for a full-quality Vista render with form-following strokes:

| kernel | Python fallbacks | WebAssembly | speedup |
|---|---|---|---|
| `flow_all` | 9.98 s | 0.24 s | 42× |
| `visible` | 1.13 s | 0.11 s | 10× |
| `gbuffer_march` | 0.53 s | 0.13 s | 4× |
| `simplify` | 0.22 s | 0.02 s | 10× |
| `cast_shadow` | 0.21 s | 0.14 s | 1.5× |

Most of what's left of a render is the numpy and scipy work in `vista.py` around these kernels.

All four test renders (Vista flow and screen, Strata flow and scan) give the same strokes with every backend: Numba,
plain Python, and WebAssembly in both wasmtime and Pyodide. Coordinates agree to within 1e-10. The
differences are in the last digits, because each platform's libm computes sin and cos slightly differently.

```
python compare.py numba OUT; python compare.py python OUT; python compare.py wasm OUT
python compare.py diff OUT
PYODIDE_INDEX_URL=/path/to/pyodide/ node bench_pyodide.mjs wasm OUT     # from browser/, after npm install
```

## Notes

- **Resident grids.** `visible` is called about 1,500 times per render (silhouettes), each time with the same
  8 MB height field. `wasmkernels.py` keeps that grid resident in the module's memory. It rewrites the grid only
  when it gets a different array, or when a sample of the same array has changed. Copying the grid on every call
  made `visible` no faster than numpy.
- **Single-threaded.** Numba runs the ray kernels across cores with `prange`. Doing the same here would need
  wasm threads, and those need cross-origin isolation headers on the site. Single-threaded WebAssembly already
  makes the kernels a small part of a render.
