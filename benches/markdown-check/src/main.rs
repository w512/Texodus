//! Run from the repository root. Compare complete trees, including byte positions.
use std::{fs, time::Instant};

macro_rules! parse {
    ($parser:ident, $source:expr) => {{
        let mut options = $parser::ParseOptions::gfm();
        options.constructs.frontmatter = true;
        options.constructs.math_flow = true;
        options.constructs.math_text = true;
        let start = Instant::now();
        let tree = $parser::to_mdast($source, &options).unwrap();
        let elapsed = start.elapsed().as_micros();
        (format!("{tree:?}"), elapsed)
    }};
}

fn check(name: &str, source: &str) -> (u128, u128) {
    let (a, before) = parse!(original, source);
    let (b, after) = parse!(patched, source);
    assert!(a == b, "AST mismatch in {name}");
    (before, after)
}

fn main() {
    println!("file,original_us,patched_us");
    for name in [
        "basic",
        "unicode",
        "unsupported",
        "gfm",
        "large-10k",
        "large-100k",
        "long-line",
    ] {
        let input = fs::read_to_string(format!("fixtures/{name}.md")).unwrap();
        let (before, after) = check(name, &input);
        println!("{name},{before},{after}");
    }
    let parts = [
        "**a _b_**",
        "> - [x] 👩🏽‍💻",
        "[x][ref]",
        "[ref]: /a",
        "A | B\n---|---\n1|2",
        "a[^n]",
        "[^n]: note",
        "~~abc~~",
        "\x60\x60\nfoo",
        "## 中文",
        "====",
        "    indent",
        "$x$",
        "<b>x</b>",
        "1. a\n   - b",
        "~~~",
        "\\*\\*",
        "www.example.org",
    ];
    for (i, a) in parts.iter().enumerate() {
        for (j, b) in parts.iter().enumerate() {
            for sep in ["", "\n", "\r\n\r\n"] {
                check(
                    &format!("{i}/{j}/{sep:?}"),
                    &format!("{a}{sep}{b}\n\n{a}\n"),
                );
            }
        }
    }
    eprintln!("{} generated inputs matched", parts.len().pow(2) * 3);
}
