# kerfwise

`kerfwise` turns a small TOML cut list into a deterministic, kerf-aware stock plan. It accounts for saw kerf, trim at both ends, limited inventories, repeated parts, and reusable offcuts. The same plan can be emitted as readable text, structured JSON, and a standalone dimensioned SVG cutting sheet.

It is useful for lumber, extrusion, conduit, dowels, trim, and other one-dimensional stock. It does **not** replace physical measurement or saw safety procedures.

## What works

- exact branch-and-bound optimization for jobs up to 18 expanded parts by default;
- deterministic best-fit decreasing for larger jobs;
- mixed stock lengths with declared quantities;
- conservative material accounting: each finished part consumes one kerf;
- reusable-offcut classification;
- text, JSON, and self-contained SVG output;
- strict TOML validation and a distinct non-zero exit on invalid or impossible jobs.

The objective is to minimize the total length of opened stock. Ties are resolved deterministically. This makes mixed inventories predictable and avoids choosing one oversized board when less total material can satisfy the same cut list.

## Install

Stable Rust 1.85 or newer is required.

```sh
cargo install --git https://github.com/nicholas-ruest/kerfwise --locked
```

Or clone and run directly:

```sh
git clone https://github.com/nicholas-ruest/kerfwise.git
cd kerfwise
cargo run --release -- examples/bookshelf.toml --svg bookshelf-plan.svg
```

## Input

```toml
units = "mm"
kerf = 3.2
end_trim = 5
min_reusable = 250

[[stock]]
label = "pine-2400"
length = 2400
quantity = 4

[[parts]]
label = "upright"
length = 920
quantity = 4

[[parts]]
label = "shelf"
length = 760
quantity = 5
```

All dimensions use the declared display unit. `end_trim` is reserved at **each** end of every opened stock piece. Kerf is charged once per finished part because each part must be separated from the remaining stock; that intentionally errs on the safe side for exact-fill layouts.

## Usage

```sh
# Readable plan
kerfwise examples/bookshelf.toml

# Machine-readable plan
kerfwise examples/bookshelf.toml --format json

# Text plus visual cutting sheet
kerfwise examples/bookshelf.toml --svg plan.svg

# Force the deterministic fallback for anything over 12 parts
kerfwise examples/bookshelf.toml --exact-limit 12
```

Example output:

```text
kerfwise plan (Exact) — 4 board(s)
 1. pine-2400 2400 mm -> upright:920 | upright:920 | offcut 453.6 (reusable)
...
```

The SVG uses blue for parts, red for kerfs, gray for end trim, green for reusable offcuts, and amber for scrap.

## Verification

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
```

CI repeats those checks on stable Rust and the Rust 1.85 minimum supported toolchain.

## Limitations

- One-dimensional crosscuts only; there is no sheet nesting, grain matching, angle cutting, defect avoidance, or rip-cut planning.
- The exact optimizer is exponential, so larger jobs deliberately use a deterministic heuristic. The selected method is present in every output.
- Dimensions are decimal floating-point values. Use one consistent unit and realistic shop precision.
- A listed offcut is theoretical; verify real stock, squareness, defects, and machine setup before cutting.

## License

MIT. See [LICENSE](LICENSE).

