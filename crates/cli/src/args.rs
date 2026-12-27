//! Command-line arguments, parsed by hand against a small per-command description.

/// A flag a command accepts. `value` flags take the next argument (or `--name=value`).
#[derive(Clone, Copy, Debug)]
pub struct Flag {
    pub long: &'static str,
    pub short: Option<char>,
    pub value: bool,
    pub help: &'static str,
}

pub const fn flag(long: &'static str, help: &'static str) -> Flag {
    Flag { long, short: None, value: false, help }
}
pub const fn opt(long: &'static str, help: &'static str) -> Flag {
    Flag { long, short: None, value: true, help }
}
pub const fn short(mut f: Flag, c: char) -> Flag {
    f.short = Some(c);
    f
}

#[derive(Clone, Debug, Default)]
pub struct Args {
    pub positional: Vec<String>,
    given: Vec<(&'static str, Option<String>)>,
}

/// A usage mistake: exit code 3.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageError(pub String);

impl Args {
    pub fn parse(argv: &[String], flags: &[Flag]) -> Result<Args, UsageError> {
        let mut out = Args::default();
        let mut i = 0;
        let mut only_positional = false;
        while i < argv.len() {
            let a = &argv[i];
            i += 1;
            if only_positional || a == "-" || !a.starts_with('-') {
                out.positional.push(a.clone());
                continue;
            }
            if a == "--" {
                only_positional = true;
                continue;
            }
            let (found, inline): (Option<&Flag>, Option<String>) = if let Some(rest) = a.strip_prefix("--") {
                let (name, inline) = match rest.split_once('=') {
                    Some((n, v)) => (n, Some(v.to_string())),
                    None => (rest, None),
                };
                (flags.iter().find(|f| f.long == name), inline)
            } else {
                let mut chars = a[1..].chars();
                let c = chars.next().unwrap();
                let rest: String = chars.collect();
                // `-Dwall=2` and `-ofile` keep the value attached
                (flags.iter().find(|f| f.short == Some(c)), if rest.is_empty() { None } else { Some(rest) })
            };
            let Some(f) = found else {
                let known: Vec<String> = flags.iter().map(|f| format!("--{}", f.long)).collect();
                let hint = reopenscad_lang::diag::suggest(a.trim_start_matches('-'), flags.iter().map(|f| f.long)).map(|s| format!("; did you mean `--{s}`?")).unwrap_or_default();
                return Err(UsageError(format!("unknown option `{a}`{hint}\n  options: {}", known.join(" "))));
            };
            if f.value {
                let v = match inline {
                    Some(v) => v,
                    None => {
                        if i >= argv.len() {
                            return Err(UsageError(format!("`{a}` needs a value: {}", f.help)));
                        }
                        i += 1;
                        argv[i - 1].clone()
                    }
                };
                out.given.push((f.long, Some(v)));
            } else {
                if inline.is_some() {
                    return Err(UsageError(format!("`--{}` takes no value", f.long)));
                }
                out.given.push((f.long, None));
            }
        }
        Ok(out)
    }

    pub fn has(&self, long: &str) -> bool {
        self.given.iter().any(|(n, _)| *n == long)
    }
    /// The last value given for a flag.
    pub fn value(&self, long: &str) -> Option<&str> {
        self.given.iter().rev().find(|(n, _)| *n == long).and_then(|(_, v)| v.as_deref())
    }
    /// Every value given for a repeatable flag, in order.
    pub fn values(&self, long: &str) -> Vec<&str> {
        self.given.iter().filter(|(n, _)| *n == long).filter_map(|(_, v)| v.as_deref()).collect()
    }
    pub fn number(&self, long: &str) -> Result<Option<f64>, UsageError> {
        match self.value(long) {
            None => Ok(None),
            Some(v) => v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(Some).ok_or_else(|| UsageError(format!("`--{long}` needs a number, got `{v}`"))),
        }
    }
}

pub fn help_text(flags: &[Flag]) -> String {
    let mut s = String::new();
    for f in flags {
        let name = match (f.short, f.value) {
            (Some(c), true) => format!("-{c}, --{} VALUE", f.long),
            (Some(c), false) => format!("-{c}, --{}", f.long),
            (None, true) => format!("--{} VALUE", f.long),
            (None, false) => format!("--{}", f.long),
        };
        s.push_str(&format!("  {name:<24} {}\n", f.help));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    const FLAGS: &[Flag] = &[short(opt("define", "name=value"), 'D'), flag("json", "json"), short(opt("output", "file"), 'o')];

    #[test]
    fn parses_flags_values_and_positionals() {
        let a = Args::parse(&v(&["a.reopenscad", "-D", "wall=2", "-Dfit=0.1:0.05:0.5", "--json", "--output=x.stl", "--", "-weird"]), FLAGS).unwrap();
        assert_eq!(a.positional, vec!["a.reopenscad", "-weird"]);
        assert_eq!(a.values("define"), vec!["wall=2", "fit=0.1:0.05:0.5"]);
        assert!(a.has("json"));
        assert_eq!(a.value("output"), Some("x.stl"));
    }

    #[test]
    fn rejects_unknown_and_missing() {
        let e = Args::parse(&v(&["--jsno"]), FLAGS).unwrap_err();
        assert!(e.0.contains("did you mean `--json`"), "{}", e.0);
        assert!(Args::parse(&v(&["-o"]), FLAGS).is_err());
        assert!(Args::parse(&v(&["--json=1"]), FLAGS).is_err());
    }
}
