//! The engine's command line. The old engine hands the commands that have moved to it (`engine/bhserve`, near the top).

use std::io::Write;

fn main() {
    bhserve_core::begin();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    // A folder's name that is no text would be changed on the way: another folder.
    if args.first().is_some_and(|a| ["_files", "_run", "_db", "_get", "_do"].contains(&a.as_str())) && std::env::args_os().any(|a| a.to_str().is_none()) {
        println!("{}a name has characters that are not valid text (UTF-8)", if args.first().is_some_and(|a| a == "_files" || a == "_run") { "no " } else { "  " });
        std::process::exit(1);
    }
    if let Some(code) = bhserve_core::Ctx::detect().and_then(|ctx| bhserve_core::act(&ctx, &args)) {
        std::process::exit(code);
    }
    let out = bhserve_core::Ctx::detect().and_then(|ctx| match args.split_first() {
        Some((first, rest)) if first == "_files" => bhserve_core::files(&ctx, rest),
        Some((first, rest)) if first == "_db" => bhserve_core::databases(&ctx, rest),
        Some((first, rest)) if first == "_run" => bhserve_core::programs(&ctx, rest),
        Some((first, rest)) if first == "_get" => bhserve_core::downloads(&ctx, rest),
        _ => bhserve_core::read(&ctx, &args),
    });
    let Some(out) = out else { std::process::exit(NOT_HERE) };
    // A closed pipe (`bhserve logs x | head -1`) is not an error.
    // First what a program complained about, then our own message.
    let _ = std::io::stderr().write_all(&out.stderr);
    let _ = std::io::stdout().write_all(&out.stdout);
    std::process::exit(out.code);
}

/// "Ask the old engine": it then does the work itself. Nothing is printed, so that its output stands alone.
const NOT_HERE: i32 = 64;
