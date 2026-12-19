// Runs compare.py under Pyodide in Node, the way the terrain worker runs the renderers, with or without the
// WebAssembly kernels.
//
//   uv build --wheel                                   # from the repo root, puts the wheel in dist/
//   cd browser && npm install
//   node terrain/kernels/bench_pyodide.mjs wasm|python|wasm-scipy OUT_DIR [preview|full]
//
// wasm-scipy uses the WebAssembly kernels with scipy and scikit-image (LINEDREAM_RASTER=scipy).
//
// PYODIDE_INDEX_URL points at a full Pyodide distribution (an unpacked release); without it packages come from
// the jsDelivr CDN.
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { loadPyodide } from "pyodide";
import { CORE_PACKAGES, TERRAIN_PACKAGES } from "../../packages.mjs";

const [backend = "wasm", outDir = "pyodide-out", quality = "full"] = process.argv.slice(2);
const here = path.dirname(fileURLToPath(import.meta.url));
const dist = path.resolve(here, "../../../dist");
const wheel = readdirSync(dist).filter((f) => /^linedream-.*\.whl$/.test(f)).sort().pop();

const py = await loadPyodide(process.env.PYODIDE_INDEX_URL ? { indexURL: process.env.PYODIDE_INDEX_URL } : {});
// With the WebAssembly module, the renderers need neither scipy nor scikit-image (see py/raster.py).
const t0 = performance.now();
await py.loadPackage([...CORE_PACKAGES, ...(backend === "wasm" ? [] : TERRAIN_PACKAGES)], { messageCallback() {} });
py.FS.mkdirTree("/wheels");
py.FS.writeFile(`/wheels/${wheel}`, readFileSync(path.join(dist, wheel)));
await py.runPythonAsync(`import micropip\nawait micropip.install("emfs:/wheels/${wheel}")`);

if (backend.startsWith("wasm")) {
  const { instance } = await WebAssembly.instantiate(readFileSync(path.join(here, "terrain_kernels.wasm")));
  py.registerJsModule("terrain_kernels_wasm", instance.exports);
}
py.FS.mkdirTree("/terrain/py");
py.FS.mkdirTree("/terrain/kernels");
for (const m of ["fastpaths.py", "wasmkernels.py", "raster.py", "strata.py", "vista.py", "terrain_app.py"]) {
  py.FS.writeFile(`/terrain/py/${m}`, readFileSync(path.join(here, "../py", m)));
}
py.FS.writeFile("/terrain/kernels/compare.py", readFileSync(path.join(here, "compare.py")));

const t1 = performance.now();
py.runPython(`
import os, sys
os.environ["LINEDREAM_NO_NUMBA"] = "1"
if ${JSON.stringify(backend)} == "python":
    os.environ["LINEDREAM_NO_WASM"] = "1"
if ${JSON.stringify(backend)} == "wasm-scipy":
    os.environ["LINEDREAM_RASTER"] = "scipy"
sys.path.insert(0, "/terrain/py")
import terrain_app
`);
const t2 = performance.now();
console.error(`load packages ${((t1 - t0) / 1000).toFixed(2)} s, import renderers ${((t2 - t1) / 1000).toFixed(2)} s`);
const report = py.runPython(`
import json, os, sys
os.environ["LINEDREAM_NO_NUMBA"] = "1"
if ${JSON.stringify(backend)} == "python":
    os.environ["LINEDREAM_NO_WASM"] = "1"
sys.path.insert(0, "/terrain/kernels")
import compare
json.dumps(compare.run("/out", ${JSON.stringify(quality)}))
`);
mkdirSync(path.join(outDir, `pyodide-${backend}`), { recursive: true });
for (const f of py.FS.readdir("/out").filter((f) => f.endsWith(".svg"))) {
  writeFileSync(path.join(outDir, `pyodide-${backend}`, f), py.FS.readFile(`/out/${f}`, { encoding: "utf8" }));
}
writeFileSync(path.join(outDir, `pyodide-${backend}.json`), report);
console.log(JSON.stringify(JSON.parse(report), null, 1));
