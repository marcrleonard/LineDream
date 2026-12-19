// Runs compare.py under Pyodide in Node, the way the terrain worker runs the renderers, with or without the
// WebAssembly kernels.
//
//   uv build --wheel                                   # from the repo root, puts the wheel in dist/
//   cd browser && npm install
//   node terrain/kernels/bench_pyodide.mjs wasm|python OUT_DIR [preview|full]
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
await py.loadPackage([...CORE_PACKAGES, ...TERRAIN_PACKAGES, "micropip"], { messageCallback() {} });
py.FS.mkdirTree("/wheels");
py.FS.writeFile(`/wheels/${wheel}`, readFileSync(path.join(dist, wheel)));
await py.runPythonAsync(`import micropip\nawait micropip.install("emfs:/wheels/${wheel}")`);

if (backend === "wasm") {
  const { instance } = await WebAssembly.instantiate(readFileSync(path.join(here, "terrain_kernels.wasm")));
  py.registerJsModule("terrain_kernels_wasm", instance.exports);
}
py.FS.mkdirTree("/terrain/py");
py.FS.mkdirTree("/terrain/kernels");
for (const m of ["fastpaths.py", "wasmkernels.py", "strata.py", "vista.py", "terrain_app.py"]) {
  py.FS.writeFile(`/terrain/py/${m}`, readFileSync(path.join(here, "../py", m)));
}
py.FS.writeFile("/terrain/kernels/compare.py", readFileSync(path.join(here, "compare.py")));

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
