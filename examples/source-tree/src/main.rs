//! `source-tree-example <dir>` prints the address of the package in `dir`.
//! `source-tree-example <dir-a> <dir-b>` says whether two packages have the
//! same address and, if not, what differs.

use std::path::Path;
use std::process::ExitCode;

use source_tree_example::{address, address_ignoring_names, changed};

fn run(args: &[String]) -> anyhow::Result<bool> {
    match args {
        [dir] => {
            let dir = Path::new(dir);
            println!("address:               {}", address(dir)?);
            println!("ignoring names:        {}", address_ignoring_names(dir)?);
            Ok(true)
        }
        [a, b] => {
            let (a, b) = (Path::new(a), Path::new(b));
            if address(a)? == address(b)? {
                println!("same address");
                return Ok(true);
            }
            println!("different address");
            for line in changed(a, b)? {
                println!("  {line}");
            }
            Ok(false)
        }
        _ => anyhow::bail!("usage: source-tree-example <dir> | <dir-a> <dir-b>"),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::from(2)
        }
    }
}
