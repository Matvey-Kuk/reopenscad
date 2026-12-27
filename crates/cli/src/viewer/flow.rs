//! `/api/flow`: the stored result of a `flow()` setup, for the page to draw.
//!
//! `kind=streamlines` answers with the engine's line block (`RSAL`), the other kinds with its
//! slice block (`RSAS`); `viz.rs` of the airflow crate writes both. JSON
//! follows the block to the end of the body. Nothing here solves anything.

use super::http::{Request, Response};
use crate::airflow_host::viz;
use crate::airflow_host::Quantity;
use crate::flowing::{self, FlowSolve};
use crate::json::Json;
use crate::session::Run;

fn bad(message: &str) -> Response {
    Response::error(400, "bad_request", message)
}

/// `setup`, `kind` (`streamlines`, `speed`, `pressure`, `temperature`) and, for a slice, `axis`
/// (0, 1, 2) and `at` (mm). Without them the slice that tells most.
pub fn flow(run: &Run, revision: usize, req: &Request) -> Result<Response, Response> {
    let setup = req.param("setup").ok_or_else(|| bad("give setup"))?;
    let what = match req.param("kind") {
        Some("streamlines") => None,
        // the average, as in the lines; the last instant of a wake is noise
        Some("speed") => Some(Quantity::MeanSpeed),
        Some("pressure") => Some(Quantity::Pressure),
        Some("temperature") => Some(Quantity::Temperature),
        _ => return Err(bad("give kind=streamlines, speed, pressure or temperature")),
    };
    let solve = run.flows.iter().find(|f| f.name == setup).ok_or_else(|| Response::error(404, "not_found", "unknown setup"))?;
    let missing = || {
        let why = match solve.result.as_ref() {
            Err(u) if !solve.not_simulated() => u.reason.clone(),
            Ok(_) => "This air flow has no heat in it.".into(),
            _ => "No stored result. Ask the agent to run check.".into(),
        };
        Response::error(404, "not_found", &why)
    };
    let (mut bytes, unit, range, note, slice) = match what {
        None => {
            let l = flowing::flow_lines(run, setup).ok_or_else(missing)?;
            (viz::streamlines_to_bytes(&l.lines), "m/s", l.range, l.note, None)
        }
        Some(q) => {
            let planes = planes(run, solve);
            let axis = match req.param("axis") {
                None => planes.first().map(|p| p.0).ok_or_else(missing)?,
                Some(a) => a.parse().ok().filter(|a| *a < 3).ok_or_else(|| bad("axis is 0, 1 or 2"))?,
            };
            let &(_, lo, hi, middle) = planes.iter().find(|p| p.0 == axis).ok_or_else(missing)?;
            let at = match req.param("at") {
                None => middle,
                Some(a) => a.parse::<f64>().ok().filter(|a| a.is_finite()).ok_or_else(|| bad("at is a position in mm"))?,
            };
            let s = flowing::flow_slice(run, setup, axis, at.clamp(lo, hi), q).ok_or_else(missing)?;
            (viz::slice_to_bytes(&s.slice), if s.unit == "C" { "°C" } else { s.unit }, s.range, s.note, Some((q, axis)))
        }
    };
    let ends = if range.0 <= range.1 { [range.0 as f64, range.1 as f64] } else { [0.0, 0.0] };
    let place = |p: Option<[f64; 3]>| Json::opt(p, |p| Json::nums(&p));
    let meta = Json::obj()
        .with("revision", Json::int(revision))
        .with("state", Json::str(&solve.state))
        .with("unit", Json::str(unit))
        .with("range", Json::nums(&ends))
        .with("note", Json::str(&note))
        .with("top", place(slice.and_then(|(q, _)| highest(solve, q))))
        .with("axis", Json::opt(slice, |(_, a)| Json::int(a)))
        .with("planes", Json::Arr(planes(run, solve).iter().map(|(axis, lo, hi, at)| Json::obj().with("axis", Json::int(*axis)).with("lo", Json::num(*lo)).with("hi", Json::num(*hi)).with("at", Json::num(*at))).collect()));
    bytes.extend_from_slice(meta.to_string().as_bytes());
    Ok(Response::new(200, "application/octet-stream", bytes).with("Cache-Control", "no-store").with("X-Model-Revision", revision.to_string()))
}

/// The slices on offer, the most telling first: axis, from, to, and where it starts.
fn planes(run: &Run, solve: &FlowSolve) -> Vec<(usize, f64, f64, f64)> {
    let Some(job) = solve.job.as_deref() else { return Vec::new() };
    let (lo, hi) = (job.setup.lo, job.setup.hi);
    flowing::flow_planes(run, &solve.name).into_iter().map(|(k, at)| (k, lo[k], hi[k], at.clamp(lo[k], hi[k]))).collect()
}

/// The centre of the cell with the highest value of the whole field.
fn highest(solve: &FlowSolve, what: Quantity) -> Option<[f64; 3]> {
    let f = &solve.result.as_ref().as_ref().ok()?.field;
    let top = |v: &mut dyn Iterator<Item = f32>| v.enumerate().filter(|x| x.1.is_finite()).max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0);
    let c = match what {
        Quantity::MeanSpeed => top(&mut f.velocity.iter().map(|v| v[0] * v[0] + v[1] * v[1] + v[2] * v[2])),
        Quantity::Speed => top(&mut f.speed.iter().copied()),
        Quantity::Pressure => top(&mut f.pressure.iter().copied()),
        Quantity::Temperature => top(&mut f.temperature.iter().copied()),
    }?;
    let cell = [c % f.n[0], c / f.n[0] % f.n[1], c / (f.n[0] * f.n[1])];
    Some([0, 1, 2].map(|k| f.origin[k] + (cell[k] as f64 + 0.5) * f.dx))
}
