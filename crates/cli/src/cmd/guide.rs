//! `reopenscad guide [TOPIC]`: a short reference written for agents. The text lives in
//! `guide/*.md` and is built into the binary.

use super::*;

pub const SUMMARY: &str = "Short language reference and workflows, written for agents";

const TOPICS: &[(&str, &str, &str)] = &[
    ("start", "the loop: edit, check, read the answer", include_str!("../../guide/start.md")),
    ("language", "syntax, values, shapes, outlines, frames", include_str!("../../guide/language.md")),
    ("parts", "parts, joints, states, print pose", include_str!("../../guide/parts.md")),
    ("checks", "check(), the measurement functions, pass / fail / unknown", include_str!("../../guide/checks.md")),
    ("split", "split(): the cut, piece names, pins, print pose", include_str!("../../guide/split.md")),
    ("comments", "pinned comments: list, answer, add a question for the person", include_str!("../../guide/comments.md")),
    ("measure", "measure EXPR, measurement files, row(), display(), fits, unknown", include_str!("../../guide/measure.md")),
    ("reverse", "from a scan to a design, step by step", include_str!("../../guide/reverse.md")),
    ("solvers", "strength and bending: checks, grid, bands, what unknown means", include_str!("../../guide/solvers.md")),
    ("materials", "material(), the table, print settings, using your own numbers", include_str!("../../guide/materials.md")),
    ("airflow", "flow(): fans, ducts, cooling, wind; what can be trusted, times", include_str!("../../guide/airflow.md")),
    ("lighten", "lighten(): a lighter shape for the same loads; settings, checks, limits", include_str!("../../guide/lighten.md")),
    ("drawover", "a clean part drawn over the solver's shape: within(), members, strut(), blend()", include_str!("../../guide/drawover.md")),
    ("loads", "loads(): holding and loading a part, the functions, failure modes", include_str!("../../guide/loads.md")),
    ("cli", "commands, options, output, exit codes", include_str!("../../guide/cli.md")),
    ("status", "what this build can and cannot do yet", include_str!("../../guide/status.md")),
];

pub fn run(argv: &[String]) -> u8 {
    let args = match parse("guide", "[TOPIC]", argv, &[HELP]) {
        Ok(a) => a,
        Err(code) => return code,
    };
    if let Some(text) = crate::update::notice() {
        print!("{text}");
    }
    let topic = args.positional.first().map(|s| s.as_str()).unwrap_or("start");
    let list = || {
        let mut l: Vec<String> = TOPICS.iter().map(|(n, what, _)| format!("  {n:<10} {what}")).collect();
        l.push(format!("  {:<10} every built-in name with its arguments, generated from the implementation", "reference"));
        l.push(format!("  {:<10} one built-in, e.g. `reopenscad guide cylinder`", "NAME"));
        l.join("\n")
    };
    if topic == "reference" {
        print!("{}", reopenscad_lang::reference_text());
        return exit::PASS;
    }
    if topic == "topics" {
        println!("{}", list());
        return exit::PASS;
    }
    if let Some(c) = super::COMMANDS.iter().find(|c| c.name == topic && !TOPICS.iter().any(|t| t.0 == topic) && reopenscad_lang::help(topic).is_none()) {
        // asked for a command: that has its own help
        println!("`reopenscad {}`: {}. Its options: `reopenscad {} --help`", c.name, c.summary, c.name);
        return exit::PASS;
    }
    match TOPICS.iter().find(|(n, _, _)| *n == topic) {
        Some((_, _, text)) => {
            // the numbers come from the table the program uses
            print!("{}", text.replace("{TABLE}\n", &reopenscad_lang::material_table()));
            if topic == "start" {
                println!("\nTopics (`reopenscad guide TOPIC`):\n{}", list());
            }
            exit::PASS
        }
        None if reopenscad_lang::signature(topic).is_some() || reopenscad_lang::help(topic).is_some() => {
            // one built-in: its arguments as the implementation has them, then what it does
            if let Some(sig) = reopenscad_lang::signature(topic) {
                println!("{sig}");
            }
            if let Some(help) = reopenscad_lang::help(topic) {
                println!("  {help}");
            }
            if let Some((sig, help)) = reopenscad_lang::setup_statement(topic) {
                println!("{sig}\n  {help}");
            }
            exit::PASS
        }
        None => {
            let hint = reopenscad_lang::diag::did_you_mean(topic, TOPICS.iter().map(|t| t.0).chain(["reference"]).chain(reopenscad_lang::reference_names()));
            // an argument such as `symmetry` has no page of its own
            let word = format!("{topic}=");
            let told: Vec<String> = TOPICS.iter().filter(|t| t.2.contains(&word)).map(|t| format!("`guide {}`", t.0)).collect();
            let told = if told.is_empty() { String::new() } else { format!("; {word} is explained in {}", told.join(", ")) };
            eprintln!("reopenscad guide: there is no topic `{topic}`{hint}{told}\n{}", list());
            exit::USAGE
        }
    }
}
