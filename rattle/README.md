# LineDream in Rattle

A port of LineDream to [Rattle](https://github.com/anthropics/rattle), Anthropic's Rust-like, verified
language (research preview, December 2026). It draws the same pictures as the Python package: the golden
test in `tests/test_all.py` and the README's quickstart produce the same SVG, number for number.

```rust
#![dialect(Rust)]

use linedream::*;
use std::process::ExitCode;

// Stage 0 needs `main` to return a byte or an ExitCode.
fn main() -> ExitCode {
    let mut canvas = Canvas::new(600.0, 400.0);
    canvas.background_color = Some(String::from("#F4EEE1"));

    let mut rings = Group::new("rings");
    let mut r = 10;
    while r < 180 {
        rings.add(Circle::new(300.0, 200.0, to_f64(r)).stroke("#1C1B18"));
        r += 10;
    }
    canvas.add(rings);

    let mut points = Vec::new();
    for x in 40..561 {
        let x = to_f64(x);
        points.push((x, 200.0 + 40.0 * trig::sin(x / 25.0)));
    }
    let mut wave = Line::new(&points).stroke("#C2410C");
    wave.rotate(-15.0);
    canvas.add(wave);

    canvas.add(Text::with_layout("LineDream", 24.0, 360.0, &Layout::new().font_size(28.0)).stroke("#1C1B18"));
    match canvas.save("hello.svg") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
```

## Layout

| Path | Contents |
|---|---|
| `linedream/` | The library crate |
| `examples/golden/` | `tests/test_all.py`, shape for shape |
| `examples/quickstart/` | The README's quickstart |
| `examples/example/` | `example.py`, the sunburst |
| `tools/compare_svg.py` | Compares two SVGs, reading numbers as floats |
| `tools/native_check.sh` | Builds the port with rustc and checks it against the golden SVG |
| `tools/build_stage0.sh` | Builds an example with Rattle's stage-0 compiler (AnTT only) |
| `tools/embed_font.py` | Regenerates the built-in font |

## What changed from Python

- **No global draw queue.** Python shapes join `Canvas.draw_queue` when they are built. Rattle has no
  `static mut`, so a sketch owns a `Canvas` and calls `canvas.add(shape)`. A `Group` owns what you add to
  it, which is what `Group.add_item` did by taking items off the queue.
- **Keyword arguments become setters.** `Circle(x, y, r, fill_color='beige')` is
  `Circle::new(x, y, r).fill("beige")`. There are also `stroke`, `stroke_width`, `fill_opacity` and, on
  paths, `closed`. The `style` field is public too.
- **Constructors return the shape that draws them.** `Line`, `Rectangle` and `Square` build a `Path`.
  `Circle` and `Point` build an `Ellipse`.
- **`Arc(..., x_y_start_coords=True)` is `Arc::starting_at(..)`.**
- **Text takes a `Layout`.** `Text("Hi", x, y, width=900, align='center', font_size=32)` is
  `Text::with_layout("Hi", x, y, &Layout::new().width(900.0).align(Align::Center).font_size(32.0))`.
  Futura Light is built in. Read any other font from `LineDream/fonts` with `Font::load` and pass it
  to `Text::with_font`.
- **Seeded randomness is included**, as `Rng` (SplitMix64), since Rattle's library has none.
  `rng.randint(a, b)` includes both ends, as Python's does.
- **Groups nest, and can hold text.** In Python they held only paths, ellipses and arcs.
- **Fixes:** `CircleMath.degrees_to_radians` now converts degrees to radians (Python's divided by π
  first). Rotating an ellipse or text about a point moves it, where Python raised an error.
- **Left out:** `Canvas.save(open_viewer=True)` (it rasterized with Cairo), `remove_by_id` and
  `frame_index`. The experimental `TextLine` wasn't exported in Python either.
- **Same as Python, on purpose:** `scale` scales about (0, 0), not the shape's center. `rotate` follows
  `BaseShape.rotate` step for step, so a rotated rectangle lands on the same coordinates.
- **Trigonometry is the crate's own.** `linedream::trig::{sin, cos}` are fdlibm's kernels in plain `f64`
  arithmetic. Rattle's library versions are proved accurate, but they use fused multiply-adds, which the
  stage-0 backend can't compile yet. Across ±20,000 radians these are within 1 ulp of glibc, and the golden
  test's coordinates come out bit for bit the same as Python's. Use them in sketches too
  (`trig::sin(x)`, not `x.sin()`), for the same reason.
- **Numbers:** whole numbers are written without `.0`. `tools/compare_svg.py` compares numbers as floats,
  so Python's `120.0` matches `120`.

## Verification

Every file is in Rattle's **Rust dialect** (`#![dialect(Rust)]` at each crate root). In this dialect a
bad index or an overflow panics, as in Rust, and Rattle proves that the crate is memory safe with no
contracts or handwritten proofs. That is the guarantee a full `bazel build` gives. The port doesn't yet
state any functional contracts (that a rotation preserves distances, say). The geometry is in `f64`, and
the library's float contracts are still thin.

## Building

Rattle needs x86-64 Linux with AVX2. There are three ways to build, from fastest to most thorough.

**Rust, for the logic.** The dialect is Rust, minus its attribute, so `tools/native_check.sh` copies the
crates to `.rs`, builds them with Cargo and compares the golden test's SVG with Python's. This checks no
Rattle semantics.

**Rattle's stage-0 compiler.** This runs Rattle's reference front end and its verified bootstrap backend
inside AnTT, so it needs only AnTT, not the self-hosted compiler. On 4 cores and 15 GiB, AnTT builds in 8
minutes, and the first build of an example takes about 40 minutes, most of it compiling `core` through
`std`. After an edit to the port, a rebuild takes about 10. It checks no contracts or borrows
(`--unproved`), but its backend's proof is checked, and the result is a real x86-64 Linux executable.

```sh
git clone https://github.com/anthropics/rattle
(cd rattle/antt && rustup target add x86_64-unknown-linux-musl)
(cd rattle/rattle && bash -c 'source bootstrap/steps.sh && build_antt')
RATTLE=$PWD/rattle/rattle tools/build_stage0.sh golden
build/golden out.svg && tools/compare_svg.py ../tests/test_master_output.svg out.svg
```

Stage 0's backend is deliberately small, and a function that uses an instruction it lacks is left as a stub
that traps when called. The port keeps to what it has, and so should sketches built this way:

- **`main` returns an `ExitCode`** (or a `u8`). Stage 0 takes no other `main`.
- **Write `to_f64(n)`, not `n as f64`.** It has no conversion between integers and floats, so
  `linedream::to_f64` builds the float from its bits. It gives the same float as the cast.
- **Use `trig::sin` and `trig::cos`.** It has no fused multiply-add, which the library's own versions use.
  The same goes for `rem_euclid`, `floor`, `round`, `sqrt` and `str::parse::<f64>`.

**The full toolchain, with proofs.** Bootstrap the compiler
([4 to 6 hours, 32 GiB](https://github.com/anthropics/rattle/blob/main/rattle/README.md#building-from-source)),
link its `rattle/` folder to `third_party/rattle`, and then:

```sh
bazel build //linedream //examples/...      # proves the crates memory safe
bazel run //examples/quickstart -- $PWD/hello.svg
```
