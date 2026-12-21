# Texodus 0.8.9

Source is the crates.io distribution of markdown 1.0.0 (Titus Wormer, MIT).
Cargo.toml, README.md, license and src are copied from the registry package.
See texodus.patch for the complete changes to edit_map, event, tokenizer,
heading_setext and gfm_table.
The workspace and benches/core select the local crate via patch.crates-io.

EditMap uses a BTreeMap to group operations by their original event offset.
Operations at the same offset preserve add and add_before ordering. After
shifting links, consume streams the original nonoverlapping ranges into one
preallocated output, without splitting the event vector for every operation.
The index avoids a quadratic search across distinct offsets. This does not
guarantee linear time for arbitrary Markdown.

Since 0.8.8, the optional event link is boxed. Most events have no link.
Keeping only a pointer in each event reduces transient parser memory.
Link ordering and source coordinates remain unchanged.

On upgrade, compare the upstream implementation before reapplying the patch.
Run cargo run --release --locked --manifest-path benches/markdown-check/Cargo.toml
from the repository root to compare with the original registry release.
The independent workspace deliberately does not inherit the application patch.
See docs/performance-062.md for the benchmark and test commands.
