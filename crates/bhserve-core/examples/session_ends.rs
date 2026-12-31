//! For windows/tests/commands.ps1: what the app does when Windows ends the session. With `cancelled` the user stops that in
//! the middle: the commands that bring back what ran are printed, one in a line.

#[cfg(windows)]
fn main() {
    let ends = std::env::args().nth(1).as_deref() == Some("really");
    let back = bhserve_core::Ctx::detect().map(|ctx| bhserve_core::session_ends(&ctx, &|| ends)).unwrap_or_default();
    back.iter().for_each(|command| println!("{}", command.join(" ")));
}
#[cfg(not(windows))]
fn main() {}
