// Runs the terrain renderers (py/vista.py, py/strata.py via py/terrain_app.py) in Pyodide, off the main thread.
//   -> {type: "init", indexURL, wheel}                   <- {type: "progress", text} ... {type: "ready", versions}
//   -> {type: "dem", grid: Float32Array, size, width_m}  <- {type: "dem", min, max}
//   -> {type: "render", id, mode, params, quality}       <- {type: "result", id, svg, seconds, strokes} | {type: "error", id, error}
import { CORE_PACKAGES, TERRAIN_PACKAGES } from "./packages.mjs";

const MODULES = ["fastpaths.py", "wasmkernels.py", "raster.py", "strata.py", "vista.py", "terrain_app.py"];
// fastpaths.py's kernels and raster.py's scipy/scikit-image stand-ins, compiled from Rust (kernels/). With it, the
// page loads only numpy; without it, scipy and scikit-image too, and the kernels fall back to plain Python and numpy.
const KERNELS = new URL("kernels/terrain_kernels.wasm", import.meta.url);
let py, app;

async function init({ indexURL, wheel }) {
  const progress = (text) => postMessage({ type: "progress", text });
  progress("Starting Python…");
  const { loadPyodide } = await import(new URL("pyodide.mjs", indexURL).href);
  // Fetch the kernels while Pyodide starts.
  const kernels = fetch(KERNELS)
    .then((r) => (r.ok ? r.arrayBuffer() : Promise.reject(new Error(`HTTP ${r.status}`))))
    .then((bytes) => WebAssembly.instantiate(bytes));
  kernels.catch(() => {}); // handled below
  py = await loadPyodide({ indexURL });
  let wasm = false;
  try {
    py.registerJsModule("terrain_kernels_wasm", (await kernels).instance.exports);
    wasm = true;
  } catch (e) {
    console.warn("terrain kernels: no WebAssembly module, using scipy, scikit-image and the Python fallbacks", e);
  }
  progress(wasm ? "Loading numpy…" : "Loading numpy, scipy, scikit-image…");
  await py.loadPackage([...CORE_PACKAGES, ...(wasm ? [] : TERRAIN_PACKAGES)], { messageCallback() {} });
  progress("Installing LineDream…");
  py.globals.set("WHEEL", wheel);
  await py.runPythonAsync("import micropip\nawait micropip.install(WHEEL)");
  progress("Loading the terrain renderers…");
  py.FS.mkdirTree("/terrain");
  for (const m of MODULES) py.FS.writeFile(`/terrain/${m}`, await (await fetch(new URL(`py/${m}`, import.meta.url))).text());
  py.runPython("import sys; sys.path.insert(0, '/terrain')");
  const usable = `
try:
    import fastpaths
    ok = fastpaths.BACKEND.startswith("wasm")
except ImportError:  # fastpaths' fallbacks need scipy
    sys.modules.pop("fastpaths", None)
    ok = False
ok`;
  if (wasm && !py.runPython(usable)) {
    // The module instantiated but Python couldn't use it: fall back to scipy and scikit-image after all.
    progress("Loading scipy, scikit-image…");
    await py.loadPackage(TERRAIN_PACKAGES, { messageCallback() {} });
  }
  app = py.pyimport("terrain_app");
  const versions = py.runPython(`
import sys
from importlib.metadata import version
import fastpaths
f"LineDream {version('linedream')} · Pyodide ${py.version} · Python {sys.version.split()[0]} · kernels: {fastpaths.BACKEND}"
`);
  postMessage({ type: "ready", versions });
}

function setDem({ grid, size, width_m }) {
  py.globals.set("GRID", grid);
  const stats = py.runPython(`
import numpy as np, terrain_app
terrain_app.set_dem(np.asarray(GRID.to_py(), dtype=np.float32), ${size}, ${width_m})
`).toJs({ dict_converter: Object.fromEntries });
  py.globals.delete("GRID");
  postMessage({ type: "dem", ...stats });
}

self.onmessage = async ({ data }) => {
  try {
    if (data.type === "init") await init(data);
    else if (data.type === "dem") setDem(data);
    else if (data.type === "render") {
      const out = JSON.parse(app.render(data.mode, JSON.stringify(data.params), data.quality));
      postMessage({ type: "result", id: data.id, quality: data.quality, ...out });
    }
  } catch (e) {
    const error = String((e && e.message) || e);
    postMessage(data.type === "init" ? { type: "fatal", error } : { type: "error", id: data.id, error });
  }
};
