use std::fs;

fn main() -> std::io::Result<()> {
    for input in [
        r"\frac{1}{2}",
        r"\sqrt{2}",
        r"\sum_{n=1}^{N} n",
        r"\begin{matrix}a&b\\c&d\end{matrix}",
        r"\frac{",
    ] {
        println!("TeX {input} => {:?}", mitex::convert_math(input, None));
    }
    fs::create_dir_all("target/diagrams")?;
    let docs = include_str!("../../../fixtures/unsupported.md");
    for (i, s) in docs.split("~~~mermaid\n").skip(1).enumerate() {
        let src = s.split("~~~").next().unwrap().trim();
        match mermaid_rs_renderer::render(src) {
            Ok(svg) => {
                println!(
                    "Mermaid {i}: {} bytes, starts with SVG: {}",
                    svg.len(),
                    svg.contains("<svg")
                );
                fs::write(format!("target/diagrams/{i}.svg"), svg)?;
            }
            Err(e) => println!("Mermaid {i}: {e}"),
        }
    }
    Ok(())
}
