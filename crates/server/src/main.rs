mod eval;

use anyhow::{Result, bail};

const USAGE: &str = "usage: rag eval --label <name> [--api <url>] [--evals <dir>]";

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((cmd, rest)) if cmd == "eval" => eval::run(eval::Options::parse(rest)?).await,
        _ => bail!(USAGE),
    }
}
