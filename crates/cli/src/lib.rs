//! ReOpenSCAD command-line tool: the build pipeline (scene to finished parts), the cache,
//! the measurement host and the commands.
//!
//! ```text
//! file ──lang──► Scene ──build──► Built { parts, states } ──host──► checks ──report──► stdout
//! ```

// `println!` and friends that stop writing when the reader has gone away
// (`reopenscad ... | head -1`), instead of panicking. The command then finishes as usual and
// exits with its normal code. Defined before the modules so that it shadows the standard ones.
#[allow(unused_macros)]
macro_rules! println {
    () => { $crate::quiet::out(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::quiet::out(format_args!("{}\n", format_args!($($arg)*))) };
}
#[allow(unused_macros)]
macro_rules! print {
    ($($arg:tt)*) => { $crate::quiet::out(format_args!($($arg)*)) };
}
#[allow(unused_macros)]
macro_rules! eprintln {
    () => { $crate::quiet::err(format_args!("\n")) };
    ($($arg:tt)*) => { $crate::quiet::err(format_args!("{}\n", format_args!($($arg)*))) };
}
#[allow(unused_macros)]
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::quiet::err(format_args!($($arg)*)) };
}

/// Writing to stdout and stderr without failing when the other end is closed.
pub mod quiet {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};

    static OUT_CLOSED: AtomicBool = AtomicBool::new(false);
    static ERR_CLOSED: AtomicBool = AtomicBool::new(false);

    fn write(to: &mut dyn Write, closed: &AtomicBool, text: std::fmt::Arguments<'_>) {
        if closed.load(Ordering::Relaxed) {
            return;
        }
        // any failure means nobody reads this stream any more: stop writing to it
        if to.write_fmt(text).is_err() {
            closed.store(true, Ordering::Relaxed);
        }
    }

    pub fn out(text: std::fmt::Arguments<'_>) {
        write(&mut std::io::stdout().lock(), &OUT_CLOSED, text);
    }

    pub fn err(text: std::fmt::Arguments<'_>) {
        write(&mut std::io::stderr().lock(), &ERR_CLOSED, text);
    }
}

pub mod activity;
pub mod airflow_host;
pub mod args;
pub mod build;
pub mod cmd;
pub mod comments;
pub mod drawn;
pub mod export;
pub mod flowing;
pub mod host;
pub mod host_scan;
pub mod import;
pub mod json;
pub mod printer;
pub mod kinds;
pub mod lighten_host;
pub mod interrupt;
pub mod lightening;
pub mod progress;
pub mod report;
pub mod session;
pub mod solving;
pub mod structure_host;
pub mod surface;
pub mod update;
pub mod viewer;
pub mod zone;

/// Part of every cache key. Changes whenever the geometry code changes.
pub const ENGINE_VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), "-", env!("REOPENSCAD_ENGINE_HASH"));

/// Exit codes of every command.
pub mod exit {
    /// Everything passed.
    pub const PASS: u8 = 0;
    /// A check failed or is unknown.
    pub const CHECK: u8 = 1;
    /// The design did not build.
    pub const BUILD: u8 = 2;
    /// Bad usage.
    pub const USAGE: u8 = 3;
}

/// The whole program: runs one command line (without the program's name) and gives its exit
/// code.
pub fn run_command_line(argv: &[String]) -> u8 {
    match argv.first().map(|s| s.as_str()) {
        None => {
            eprint!("{}", cmd::usage());
            exit::USAGE
        }
        Some("--help" | "-h" | "help") => {
            print!("{}", cmd::usage());
            exit::PASS
        }
        Some("--version" | "-V") => {
            println!("reopenscad {}", ENGINE_VERSION);
            // the first line names the geometry engine only; each solver has an id of its own
            println!("solvers    strength {}, lighten {}, airflow {}", env!("REOPENSCAD_SOLVER_HASH"), env!("REOPENSCAD_LIGHTEN_HASH"), env!("REOPENSCAD_FLOW_HASH"));
            let graphics = flowing::gpu_wanted(None).map_err(str::to_string).and_then(|()| airflow_host::gpu_available());
            println!("airflow    {}", graphics.map_or_else(|why| format!("runs on the processor: {why}"), |name| format!("runs on the graphics processor ({name})")));
            exit::PASS
        }
        Some(name) => match cmd::find(name) {
            Some(c) => match std::panic::catch_unwind(|| {
                activity::begin(name, &argv[1..]);
                let code = (c.run)(&argv[1..]);
                activity::end(code);
                code
            }) {
                Ok(code) => code,
                Err(_) => {
                    activity::end(exit::BUILD);
                    // the panic message is already on stderr
                    println!("ERROR  internal error in `{name}`; this is a bug in ReOpenSCAD, not in the design");
                    exit::BUILD
                }
            },
            None => {
                let hint = reopenscad_lang::diag::did_you_mean(name, cmd::COMMANDS.iter().map(|c| c.name));
                eprintln!("reopenscad: there is no command `{name}`{hint}\n");
                eprint!("{}", cmd::usage());
                exit::USAGE
            }
        },
    }
}
