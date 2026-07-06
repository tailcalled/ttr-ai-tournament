//! Tournament running as a library: lineup enumeration, game execution,
//! replay writing (format in `ttr-protocol`), and summary statistics. The
//! `ttr-runner` binary is a thin CLI over [`run::run_tournament`];
//! `ttr-correlate` compares summaries across runs (modes, maps, rules).

pub mod lineup;
pub mod run;
pub mod summary;
