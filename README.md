# zipzap

Fast in-memory ZIP append: replace or add stored (uncompressed) entries without recompressing the whole archive.

## Install

```sh
cargo add zipzap
```

## Usage

```rust
use zipzap::replace_or_add_stored;

// `zip_bytes` is an existing ZIP file loaded into memory.
let updated = replace_or_add_stored(zip_bytes, "config.json", b"{\"version\":2}", None, None)?;

// Write `updated` back to disk / OPFS / wherever.
```

To replace or add multiple files in one pass:

```rust
use zipzap::replace_or_add_multiple_stored;

let updated = replace_or_add_multiple_stored(
    zip_bytes,
    &[("a.txt", b"hello"), ("b.txt", b"world")],
    None,
    None,
)?;
```

The optional `mod_time` / `mod_date` parameters accept MS-DOS time/date values. Pass `None` to store zeros.

## WebAssembly / OPFS

Enable the `wasm` feature to get `wasm-bindgen` exports (`zip_replace_or_add_stored` and `zip_replace_or_add_multiple_stored`) that work in browser and Deno environments.

```toml
zipzap = { version = "0.1", features = ["wasm"] }
```

## Docs

[docs.rs/zipzap](https://docs.rs/zipzap)

## License

MIT
