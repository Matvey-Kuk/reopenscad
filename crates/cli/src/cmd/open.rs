//! `reopenscad open [FILE]`: show a design in the viewer on 127.0.0.1. One viewer serves all
//! designs: the first `open` is the viewer, and the later ones give it their file and stay
//! ready to take its place.

use super::*;
use crate::viewer;
use std::path::{Path, PathBuf};

pub const SUMMARY: &str = "Start the viewer";

const FLAGS: &[Flag] = &[
    opt("port", "a separate viewer on this port (default: the one viewer for all designs, on 7373; 0 picks any free port)"),
    flag("link", "only say whether the design is shown now: its link, or the command that opens it (exit 1); starts nothing"),
    flag("no-browser", "do not open the browser; print the address only"),
    opt("assets", "serve the page's files from this folder instead of the built-in ones (for work on the page)"),
    NO_CACHE,
    JOBS,
    HELP,
];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("open", "[FILE] [--port N] [--no-browser] [--link]", argv, FLAGS) {
        Ok(a) => a,
        Err(code) => return code,
    };
    match run_inner(&args) {
        Ok(code) => code,
        Err(e) => usage_error("open", &e),
    }
}

/// The design to open when none is named: the only one in this folder.
fn only_design_here() -> Result<String, UsageError> {
    let mut found: Vec<String> = std::fs::read_dir(".")
        .map_err(|e| UsageError(format!("cannot list this folder: {e}")))?
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(|s| s.to_string()))
        .filter(|n| n.ends_with(".reopenscad") && !n.ends_with(".measure.reopenscad") && !n.starts_with('.'))
        .collect();
    found.sort();
    match found.len() {
        1 => Ok(found.remove(0)),
        0 => Err(UsageError("give a design file, such as `case.reopenscad`; this folder has none".into())),
        _ => Err(UsageError(format!("this folder has {} designs; name one: {}", found.len(), report::shorten(found, 8, "files").join(" ")))),
    }
}

fn run_inner(args: &Args) -> Result<u8, UsageError> {
    if args.positional.len() > 1 {
        return Err(UsageError(format!("open takes one design file, got {}", args.positional.len())));
    }
    let file = match args.positional.first() {
        Some(f) => f.clone(),
        None => only_design_here()?,
    };
    let address = crate::session::Address::parse(&file);
    if address.rev.is_some() || address.part.is_some() {
        return Err(UsageError("open shows the design on disk; leave `@REV` and `#Part` out".into()));
    }
    if !Path::new(&address.path).is_file() {
        return Err(UsageError(format!("there is no file `{}`", address.path)));
    }
    let design = Path::new(&address.path).canonicalize().map_err(|e| UsageError(format!("cannot open `{}`: {e}", address.path)))?;
    let port = match args.number("port")? {
        None => None,
        Some(p) if p.fract() == 0.0 && (0.0..=65535.0).contains(&p) => Some(p as u16),
        Some(_) => return Err(UsageError("`--port` needs a whole number from 0 to 65535".into())),
    };
    if args.has("link") {
        use viewer::hub::{open_command, shown, Shown};
        let name = report::file_name(&address.path);
        return Ok(match shown(&design, port) {
            Shown::At(url) => {
                println!("SHOWN  {url}  {name}");
                exit::PASS
            }
            Shown::Not(at) => {
                println!("NOT SHOWN  {name} was not opened in the viewer that runs; open it (in the background): {}", open_command(&address.path, port.or(at)));
                exit::CHECK
            }
            Shown::NoViewer => {
                println!("NOT SHOWN  no viewer runs; start it (in the background): {}", open_command(&address.path, port));
                exit::CHECK
            }
        });
    }
    let assets = match args.value("assets") {
        None => None,
        Some(dir) => {
            let p = PathBuf::from(dir);
            if !p.join("index.html").is_file() {
                return Err(UsageError(format!("`--assets {dir}`: the folder has no index.html")));
            }
            Some(p.canonicalize().map_err(|e| UsageError(format!("`--assets {dir}`: {e}")))?)
        }
    };
    let mut opts = viewer::Options { design, port, assets, how: viewer::hub::How { disk_cache: !args.has("no-cache"), threads: jobs(args)? }, after: None, behind: 0 };
    let name = report::file_name(&address.path);
    let mut first = true;
    loop {
        let place = match viewer::place(&opts) {
            Ok(x) => x,
            Err(e) => {
                println!("ERROR  {e}");
                return Ok(exit::BUILD);
            }
        };
        let (port, how) = match &place {
            viewer::Place::Here(_, hub) => (hub.port, "Ctrl-C stops"),
            viewer::Place::In(r, _) => (r.port, "in the viewer that runs already"),
        };
        let url = viewer::hub::url(port, &opts.design);
        // the answer first: where to look
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), "VIEWER  {url}  {name}  ({how})");
        let _ = std::io::stdout().flush();
        if first && !args.has("no-browser") && !viewer::open_browser(&url) {
            crate::viewer::say!("  warn   could not start a browser; open {url} yourself");
        }
        first = false;
        match place {
            viewer::Place::Here(listener, hub) => viewer::serve(listener, hub),
            viewer::Place::In(running, note) => {
                if let Some(n) = note {
                    crate::viewer::say!("  warn   {n}");
                }
                viewer::follow(&running);
                // who takes over goes on at the same address with the same page
                opts.after = Some(running.port);
                opts.behind = opts.behind.max(running.built);
                opts.assets = running.assets;
                crate::viewer::say!("  note   that viewer has stopped");
                // a newer version that took over is there by now; else one of those that wait goes on
                std::thread::sleep(std::time::Duration::from_millis(500 + u64::from(std::process::id() % 700)));
            }
        }
    }
}
