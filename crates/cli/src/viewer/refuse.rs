//! What is said about a file that is not open here: to a person on the page, and to an agent that
//! reads the raw answer. Such an address is a 404, so that a look with `curl` shows the mistake.

use super::http::{Request, Response};
use crate::json::Json;
use std::path::Path;

pub struct Refusal {
    status: u16,
    code: &'static str,
    /// For the person.
    message: String,
    /// What the agent runs to open the file, when there is such a design.
    command: Option<String>,
}

impl Refusal {
    /// Only of design files it is told whether they exist: about any other path nothing is said.
    /// `port` is that of a viewer apart, which `open` finds only when it is named.
    pub fn of(path: &str, port: Option<u16>) -> Refusal {
        let design = path.starts_with('/') && path.ends_with(".reopenscad") && !path.split('/').any(|s| s == "..") && !path.chars().any(|c| c.is_control());
        if !design {
            return Refusal { status: 403, code: "not_opened", message: "This viewer shows only designs that were opened in it: files that end in .reopenscad, by their absolute path.".into(), command: None };
        }
        if !Path::new(path).is_file() {
            return Refusal { status: 404, code: "no_such_file", message: "There is no file at this path. It may be misspelled, moved, renamed or deleted.".into(), command: None };
        }
        Refusal { status: 403, code: "not_opened", message: "This viewer shows only designs that were opened in it. Ask the agent to open this one.".into(), command: Some(super::hub::open_command(path, port)) }
    }

    /// The file of an opened design is not there any more.
    pub fn gone() -> Refusal {
        Refusal { status: 404, code: "file_gone", message: "The file of this design is not there any more. It was moved, renamed or deleted.".into(), command: None }
    }

    /// The answer of an address below `/api/`.
    pub fn api(&self) -> Response {
        Response::json(self.status, &Json::obj().with("error", Json::obj().with("code", Json::str(self.code)).with("message", Json::str(&self.message)).with("command", Json::opt(self.command.as_deref(), Json::str))))
    }

    /// For an agent: what is wrong, what to run, where the right link comes from.
    fn text(&self, path: &str) -> String {
        let path: String = path.chars().map(|c| if c.is_control() { '?' } else { c }).collect();
        match &self.command {
            Some(c) => format!("NOT OPENED  {path} is not open in this viewer.\nRun:  {c}\nTake the link from its output (the line that starts with VIEWER). Do not build links by hand.\n"),
            None if self.code == "not_opened" => format!("NOT OPENED  {path} is not open in this viewer.\n{}\n", self.message),
            None => format!("NO SUCH FILE  {path}\n{}\nWhen the path is right, run `reopenscad open` with it and take the link from its output.\n", self.message),
        }
    }

    /// The answer to the address of the page: always 404. `page` is the page itself, which shows
    /// the reason to a person; the text stands at its start for whoever reads the source.
    pub fn page(&self, req: &Request, path: &str, page: Option<Response>) -> Response {
        let text = self.text(path);
        let wants_page = req.header("accept").is_some_and(|a| a.to_ascii_lowercase().contains("text/html"));
        let r = match page.filter(|_| wants_page) {
            Some(mut r) => {
                let html = String::from_utf8_lossy(&r.body).into_owned();
                let safe = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                r.body = html.replacen("<head>", &format!("<head>\n<meta name=\"refused\" content=\"{}\">", safe.replace('"', "&quot;")), 1).replacen("<body>", &format!("<body>\n<pre hidden>{safe}</pre>"), 1).into_bytes();
                r.status = 404;
                r
            }
            None => Response::new(404, "text/plain; charset=utf-8", text.into_bytes()),
        };
        r.with("Cache-Control", "no-store").with("Vary", "Accept")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_given_only_for_a_design_that_is_there() {
        for p in ["/etc/hosts", "a.reopenscad", "", "/a\nrm.reopenscad", "/a/../b.reopenscad"] {
            let r = Refusal::of(p, None);
            assert!(r.code == "not_opened" && r.command.is_none() && r.text(p).lines().count() == 2, "{p}");
        }
        assert_eq!(Refusal::of("/no/such.reopenscad", None).code, "no_such_file");
    }
}
