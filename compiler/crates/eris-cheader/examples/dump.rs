use std::path::PathBuf;

fn main() {
    let path = std::env::args().nth(1).expect("header path");
    let extra: Vec<PathBuf> = std::env::args().skip(2).map(PathBuf::from).collect();
    let mut dirs = vec![
        PathBuf::from("/usr/include"),
        PathBuf::from("/usr/local/include"),
    ];
    if let Some(parent) = PathBuf::from(&path).parent() {
        dirs.push(parent.to_path_buf());
    }
    dirs.extend(extra);
    match eris_cheader::parse_header(&PathBuf::from(&path), &dirs) {
        Ok(module) => {
            println!("=== SOURCE ===\n{}", module.source);
            println!("=== VARIADIC ===\n{:?}", module.variadic);
            println!("=== SKIPPED ({}) ===", module.skipped.len());
            for s in &module.skipped {
                println!("{s}");
            }
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}
