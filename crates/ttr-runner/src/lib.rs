//! Tournament running as a library: lineup enumeration, game execution,
//! replay writing, and summary statistics. The `ttr-runner` binary is a thin
//! CLI over [`run::run_tournament`]; `ttr-correlate` compares summaries
//! across runs (modes, maps, rules).

pub mod lineup;
pub mod replay;
pub mod run;
pub mod summary;
