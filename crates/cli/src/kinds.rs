//! What sort of check a check is: how its answer is found, told from the measurements it reads.

use crate::session::{CheckResult, Run};

/// From cheap to expensive. A check that mixes them is of the most expensive one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Sizes, gaps, overlaps, volume.
    Geometry,
    /// Can it be printed well: walls, overhangs.
    Printing,
    /// Read from a solved `loads()`.
    Strength,
    /// Read from a solved `flow()`.
    Airflow,
    /// Read from a solved `lighten()`.
    Lightening,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Geometry => "geometry",
            Kind::Printing => "printing",
            Kind::Strength => "strength",
            Kind::Airflow => "airflow",
            Kind::Lightening => "lightening",
        }
    }
    /// Of a measurement function of the language.
    pub fn of_function(name: &str) -> Kind {
        match name {
            "thickness" | "overhang" | "overhangs" => Kind::Printing,
            n if crate::lightening::is_lighten_function(n) => Kind::Lightening,
            n if crate::flowing::is_flow_function(n) => Kind::Airflow,
            n if crate::solving::is_solver_function(n) && n != "mass" => Kind::Strength,
            _ => Kind::Geometry,
        }
    }
}

/// The kind of a check, and the simulation it reads if it is of such a kind.
pub fn kind<'a>(run: &Run, c: &'a CheckResult) -> (Kind, Option<&'a str>) {
    // what was called says it for functions of the design; the text also has what was not
    // reached because an earlier part of the condition had decided
    let words = c.text.split(|x: char| !x.is_alphanumeric() && x != '_').filter(|w| reopenscad_lang::HOST_FUNCTIONS.iter().any(|h| h.name == *w));
    let mut kind = c.calls.iter().copied().chain(words).map(Kind::of_function).max().unwrap_or(Kind::Geometry);
    let of = |s: &str| if run.flows.iter().any(|f| f.name == s) { Kind::Airflow } else if run.lightened.iter().any(|l| l.name == s) { Kind::Lightening } else { Kind::Strength };
    // any check of a part waits until it is lightened: that alone does not change what it is about
    for s in c.setups.iter().filter(|s| of(s) != Kind::Lightening) {
        kind = kind.max(of(s));
    }
    if kind < Kind::Strength && !c.setups.is_empty() {
        kind = Kind::Lightening;
    }
    let study = c.setups.iter().find(|s| kind >= Kind::Strength && of(s) == kind);
    (kind, study.map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_measurement_is_of_the_kind_of_what_answers_it() {
        for (f, k) in [("gap", "geometry"), ("mass", "geometry"), ("volume", "geometry"), ("thickness", "printing"), ("overhang", "printing"), ("safety", "strength"), ("bend", "strength"), ("reaction", "strength"), ("flow_rate", "airflow"), ("max_temperature", "airflow"), ("drag", "airflow"), ("saved", "lightening")] {
            assert!(reopenscad_lang::HOST_FUNCTIONS.iter().any(|h| h.name == f), "{f} is no measurement any more");
            assert_eq!(Kind::of_function(f).name(), k, "{f}");
        }
        // a new measurement that reads a setup is never taken for geometry
        for h in reopenscad_lang::HOST_FUNCTIONS {
            if h.params.iter().any(|p| p.name == "setup") {
                assert!(Kind::of_function(h.name) >= Kind::Strength, "{}", h.name);
            }
        }
    }
}
