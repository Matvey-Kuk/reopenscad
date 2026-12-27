//! The commands. Each is a module with a `SUMMARY` and a `run(args) -> u8` (the exit code).
//! Adding a command is one line in the list below.

use crate::args::{flag, opt, short, Args, Flag, UsageError};
use crate::exit;
use crate::json::Json;
use crate::report;
use crate::session::{Failure, RunOptions};

pub struct Command {
    pub name: &'static str,
    pub summary: &'static str,
    pub run: fn(&[String]) -> u8,
}

macro_rules! commands {
    ($($name:ident),* $(,)?) => {
        $(pub mod $name;)*
        pub const COMMANDS: &[Command] = &[
            $(Command { name: stringify!($name), summary: $name::SUMMARY, run: $name::run },)*
        ];
    };
}

commands!(check, info, measure, members, render, scan, compare, export, open, comments, guide);

pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

pub fn usage() -> String {
    let mut s = String::from("ReOpenSCAD: build and check a design from the command line.\n\nusage: reopenscad COMMAND [ARGS]\n\n");
    for c in COMMANDS {
        s.push_str(&format!("  {:<10} {}\n", c.name, c.summary));
    }
    s.push_str("\n`reopenscad COMMAND --help` lists a command's options. `reopenscad guide` is the reference.\n");
    s.push_str("exit codes: 0 pass, 1 a check failed or is unknown, 2 the design did not build, 3 bad usage\n");
    s
}

// ---------- shared by the commands ----------

pub const DEFINE: Flag = short(opt("define", "name=value replaces a top-level variable; name=a:step:b tries a range"), 'D');
pub const JSON: Flag = flag("json", "write the complete result as JSON");
pub const PART: Flag = opt("part", "limit what is shown or exported to this part, or to the parts of this assembly (repeatable)");
pub const STATE: Flag = opt("state", "the arrangement to show or measure in");
pub const TIMEOUT: Flag = opt("timeout", "stop after this many seconds");
pub const NO_CACHE: Flag = flag("no-cache", "do not read or write the .cache directory");
pub const TIMINGS: Flag = flag("timings", "print where the time went, to stderr");
pub const JOBS: Flag = opt("jobs", "number of threads (default: all cores)");
pub const NO_SOLVE: Flag = flag("no-solve", "do not solve any loads() or flow(): use stored results, the rest is unknown");
pub const ONLY: Flag = opt("only", "solve only this loads(), flow() or \"lighten PART\", and what it needs (repeatable); the others use stored results");
pub const SOLVE_LIMIT: Flag = opt("solve-limit", "seconds one loads() or flow() may take to solve before it is unknown (default 600), or a whole lighten() (default 1800 for each of its setups)");
pub const GPU: Flag = flag("gpu", "solve flow() on the graphics processor of a Mac; where there is none, or it fails, the processor does it");
pub const NO_GPU: Flag = flag("no-gpu", "solve flow() on the processor only");
pub const BIG: Flag = flag("big", "allow a solve that needs more than 4 GB of memory");
pub const HELP: Flag = short(flag("help", "show this help"), 'h');

pub fn usage_error(command: &str, e: &UsageError) -> u8 {
    eprintln!("reopenscad {command}: {}", e.0);
    eprintln!("try `reopenscad {command} --help`");
    exit::USAGE
}

/// Parse a command's arguments. `Err` holds the exit code to return (help was printed, or usage was wrong).
pub fn parse(command: &str, synopsis: &str, argv: &[String], flags: &[Flag]) -> Result<Args, u8> {
    let args = Args::parse(argv, flags).map_err(|e| usage_error(command, &e))?;
    if args.has("help") {
        println!("usage: reopenscad {command} {synopsis}\n\n{}", crate::args::help_text(flags));
        return Err(exit::PASS);
    }
    Ok(args)
}

/// `-D name=value` pairs as written.
pub fn defines(args: &Args) -> Result<Vec<(String, String)>, UsageError> {
    let mut out = Vec::new();
    for d in args.values("define") {
        match d.split_once('=') {
            Some((n, v)) if !n.trim().is_empty() && !v.trim().is_empty() => out.push((n.trim().to_string(), v.trim().to_string())),
            _ => return Err(UsageError(format!("`-D {d}`: write `-D name=value`"))),
        }
    }
    Ok(out)
}

pub fn jobs(args: &Args) -> Result<Option<usize>, UsageError> {
    match args.number("jobs")? {
        None => Ok(None),
        Some(n) if n >= 1.0 && n.fract() == 0.0 => Ok(Some(n as usize)),
        Some(_) => Err(UsageError("`--jobs` needs a whole number of 1 or more".into())),
    }
}

/// The one design file a command works on.
pub fn design_file(args: &Args) -> Result<String, UsageError> {
    let Some(first) = args.positional.first() else {
        return Err(UsageError("give a design file, such as `case.reopenscad`".into()));
    };
    let addr = crate::session::Address::parse(first);
    if addr.rev.is_none() && !std::path::Path::new(&addr.path).is_file() {
        return Err(UsageError(format!("there is no file `{}`", addr.path)));
    }
    Ok(first.clone())
}

/// `--timeout N`: after N seconds, report and leave with exit code 2. Ctrl-C works regardless.
pub fn arm_timeout(args: &Args, json: bool, command: &'static str) -> Result<(), UsageError> {
    let Some(secs) = args.number("timeout")? else { return Ok(()) };
    if secs <= 0.0 {
        return Err(UsageError("`--timeout` needs a number of seconds greater than 0".into()));
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs_f64(secs));
        let message = format!("timed out after {} s (--timeout)", reopenscad_lang::fmt_num(secs));
        if json {
            let f = Failure { message, kind: "timeout".into(), ..Failure::default() };
            println!("{}", error_json(command, "", &f, secs));
        } else {
            println!("ERROR  {message}");
        }
        std::process::exit(exit::BUILD as i32);
    });
    Ok(())
}

pub fn error_json(command: &str, file: &str, f: &Failure, seconds: f64) -> Json {
    Json::obj()
        .with("command", Json::str(command))
        .with("file", Json::str(file))
        .with("result", Json::str("error"))
        .with("exit_code", Json::int(exit::BUILD as usize))
        .with("seconds", Json::num(seconds))
        .with("error", report::failure_json(f))
}

/// Report a design that did not build. Returns exit code 2.
pub fn report_failure(command: &str, file: &str, f: &Failure, seconds: f64, json: bool) -> u8 {
    if json {
        println!("{}", error_json(command, file, f, seconds));
    } else {
        println!("ERROR  did not build, {}", report::seconds(seconds));
        for l in report::failure_lines(f) {
            println!("{l}");
        }
    }
    if let Some(src) = &f.source {
        eprintln!("{src}");
    }
    exit::BUILD
}

/// Warnings (repeats merged) and echoes of a scene, to stderr.
///
/// A command that evaluates a design more than once (both sides of `compare`, `measure
/// --with`, the design and its measurement file) says each line once.
pub fn print_diagnostics(scene: &reopenscad_lang::Scene, notices: &[String]) {
    for n in notices {
        say_once(format!("  warn   {n}"));
    }
    for w in report::shorten(report::merge_repeats(&report::warnings_of(scene)), 20, "warnings") {
        say_once(w);
    }
    print_echoes(scene.echoes.iter().map(|e| e.text.as_str()));
}

pub fn print_echoes<'a>(texts: impl Iterator<Item = &'a str>) {
    let echoes: Vec<String> = texts.map(|e| format!("  echo   {e}")).collect();
    for e in report::shorten(report::merge_repeats(&echoes), 20, "echoes") {
        say_once(e);
    }
}

/// Writes a line to stderr unless this process has already written the same line.
fn say_once(line: String) {
    static SAID: std::sync::Mutex<Option<std::collections::HashSet<String>>> = std::sync::Mutex::new(None);
    if SAID.lock().unwrap().get_or_insert_with(Default::default).insert(line.clone()) {
        eprintln!("{line}");
    }
}

/// Options of a run that come straight from the shared flags.
pub fn run_options(args: &Args) -> Result<RunOptions, UsageError> {
    Ok(RunOptions { overrides: defines(args)?, expr: args.value("expr").map(|s| s.to_string()), solve: solve_options(args)?, ..RunOptions::default() })
}

/// `--no-solve`, `--solve-limit` and `--big`. Commands with these flags solve what is needed.
pub fn solve_options(args: &Args) -> Result<crate::solving::SolveOptions, UsageError> {
    let limit = match args.number("solve-limit")? {
        None => crate::solving::LIMIT,
        Some(s) if s > 0.0 => s,
        Some(_) => return Err(UsageError("`--solve-limit` needs a number of seconds greater than 0".into())),
    };
    Ok(crate::solving::SolveOptions { run: !args.has("no-solve"), limit, limited: args.value("solve-limit").is_some(), big: args.has("big"), only: args.values("only").iter().map(|s| s.to_string()).collect(), shapes: None, gpu: if args.has("no-gpu") { Some(false) } else { args.has("gpu").then_some(true) } })
}
