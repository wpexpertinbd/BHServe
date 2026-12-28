//! The engine's command line. The old engine hands the commands that have moved to it (`engine/bhserve`, near the top).

use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // A folder's name that is no text would be changed on the way: another folder.
    if args.first().is_some_and(|a| a == "_files") && std::env::args_os().any(|a| a.to_str().is_none()) {
        println!("no a name has characters that are not valid text (UTF-8)");
        std::process::exit(1);
    }
    let out = bhserve_core::Ctx::detect().and_then(|ctx| match args.split_first() {
        Some((first, rest)) if first == "_files" => bhserve_core::files(&ctx, rest),
        _ => bhserve_core::read(&ctx, &args),
    });
    let Some(out) = out else { std::process::exit(NOT_HERE) };
    // A closed pipe (`bhserve logs x | head -1`) is not an error.
    let _ = std::io::stdout().write_all(&out.stdout);
    let _ = std::io::stderr().write_all(&out.stderr);
    std::process::exit(out.code);
}

/// "Ask the old engine": it then does the work itself. Nothing is printed, so that its output stands alone.
const NOT_HERE: i32 = 64;
