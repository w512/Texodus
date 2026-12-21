use std::{env, fs, io, path::Path, time::Instant};
use texodus_core::{files::*, preview};

fn rewrite(path: &Path) -> io::Result<()> {
    let loaded = open(path)?;
    let request = WriteRequest {
        path: loaded.disk.path,
        expected: Some(loaded.disk.hash),
        format: loaded.disk.format,
        text: loaded.text,
        occupied: vec![],
    };
    if !matches!(request.save()?, Outcome::Written(_)) {
        return Err(io::Error::other("Conflict"));
    }
    Ok(())
}
fn edits() -> io::Result<()> {
    println!("file,run,update_us,headings,blocks,reused");
    for name in ["large-10k.md", "large-100k.md"] {
        let mut source = fs::read_to_string(Path::new("fixtures").join(name))?;
        let mut page = preview::Preview::live(&source, &Default::default());
        let last = page.headings.last().unwrap().byte;
        for run in 1usize..=10 {
            // Alternate between the first and last heading, including the part
            // at the far end. Insertion shifts subsequent byte ranges.
            let index = if run % 2 == 1 {
                0
            } else {
                page.headings.len() - 1
            };
            let byte = page.headings[index].byte + 3;
            source.insert(byte, 'x');
            let start = Instant::now();
            let next = preview::Preview::live(&source, &page);
            let elapsed = start.elapsed().as_micros();
            assert_eq!(next.headings.len(), page.headings.len());
            assert_eq!(
                next.headings[index].label,
                format!("x{}", page.headings[index].label)
            );
            assert_eq!(next.headings.last().unwrap().byte, last + run.div_ceil(2));
            assert_eq!(next.blocks.len(), page.blocks.len());
            assert!(next.reused >= page.blocks.len() - 1);
            println!(
                "{name},{run},{elapsed},{},{},{}",
                next.headings.len(),
                next.blocks.len(),
                next.reused
            );
            page = next;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    match env::args().nth(1).as_deref() {
        Some("--edits") => return edits(),
        Some("--html") => {
            let file = open(Path::new("fixtures/basic.md"))?;
            let page = preview::parse(&file.text);
            print!("{}", texodus_core::export::html(&file.text, &page));
            return Ok(());
        }
        Some("--metadata") => return rewrite(Path::new("target/probe.md")),
        None => (),
        _ => return Err(io::Error::other("Expected --html, --edits or --metadata")),
    }
    let dir = tempfile::tempdir()?;
    println!("file,run,read_decode_us,blocks_us,save_us,blocks,limited");
    for name in [
        "basic.md",
        "unicode.md",
        "unsupported.md",
        "large-10k.md",
        "large-100k.md",
        "long-line.md",
    ] {
        let original = fs::read(Path::new("fixtures").join(name))?;
        let path = dir.path().join(name);
        fs::write(&path, &original)?;
        for i in 1..=10 {
            let start = Instant::now();
            let loaded = open(&path)?;
            let read = start.elapsed().as_micros();
            let start = Instant::now();
            let page = preview::parse(&loaded.text);
            let parse = start.elapsed().as_micros();
            let request = WriteRequest {
                path: loaded.disk.path,
                expected: Some(loaded.disk.hash),
                format: loaded.disk.format,
                text: loaded.text,
                occupied: vec![],
            };
            let start = Instant::now();
            assert!(matches!(request.save()?, Outcome::Written(_)));
            let write = start.elapsed().as_micros();
            assert_eq!(fs::read(&path)?, original);
            println!(
                "{name},{i},{read},{parse},{write},{},{}",
                page.blocks.len(),
                page.limited
            )
        }
    }
    Ok(())
}
