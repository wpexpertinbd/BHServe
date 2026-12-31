//! The engine's command line. `engine/bhserve` (Windows: `bhserve.exe`) starts it.

use bhserve_core::{Ctx, Output};
use std::io::Write;

fn main() {
    bhserve_core::begin();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // A folder's name that is no text would be changed on the way: another folder.
    if std::env::args_os().any(|a| a.to_str().is_none()) {
        println!("  a name has characters that are not valid text (UTF-8)");
        std::process::exit(1);
    }
    // No word at all: the check of this computer.
    let args = if args.is_empty() { vec!["doctor".to_string()] } else { args };
    let Some(ctx) = Ctx::detect() else {
        println!("  BHServe can't tell where your home folder is");
        std::process::exit(1);
    };
    #[cfg(unix)]
    let refused = bhserve_core::refused(&ctx);
    #[cfg(windows)]
    let refused = None;
    let out = refused.or_else(|| answer(&ctx, &args));
    let Some(out) = out else { std::process::exit(NOT_HERE) };
    // A closed pipe (`bhserve logs x | head -1`) is not an error.
    // First what a program complained about, then our own message.
    let _ = std::io::stderr().write_all(&out.stderr);
    let _ = std::io::stdout().write_all(&out.stdout);
    std::process::exit(out.code);
}

fn answer(ctx: &Ctx, args: &[String]) -> Option<Output> {
    if let Some(code) = bhserve_core::act(ctx, args) {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if let Some((kind, rest)) = args.split_first().filter(|(k, _)| k.starts_with('_')) {
        return bhserve_core::step(ctx, kind, rest);
    }
    bhserve_core::read(ctx, args)
}

/// This program does not know the command. Nothing was printed.
const NOT_HERE: i32 = 64;
