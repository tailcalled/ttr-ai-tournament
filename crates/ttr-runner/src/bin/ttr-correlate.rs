//! Rank-correlate tournament summaries: does 1v1 predict melee? Do rankings
//! transfer across maps or locomotive rules? Stateless — point it at any set
//! of summary.json files.
//!
//! Usage: ttr-correlate <summary.json> <summary.json> [more...]

use ttr_runner::summary::Summary;

fn main() {
    let paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.len() < 2 {
        eprintln!("usage: ttr-correlate <summary.json> <summary.json> [more...]");
        std::process::exit(2);
    }
    let summaries: Vec<(String, Summary)> = paths
        .iter()
        .map(|p| {
            let text = std::fs::read_to_string(p).unwrap_or_else(|e| {
                eprintln!("error reading {p}: {e}");
                std::process::exit(1);
            });
            let s: Summary = serde_json::from_str(&text).unwrap_or_else(|e| {
                eprintln!("error parsing {p}: {e}");
                std::process::exit(1);
            });
            let label = format!("{}/{}/{}({}p)", s.map_name, s.mode, s.locomotive_rule, s.players);
            (label, s)
        })
        .collect();

    for i in 0..summaries.len() {
        for j in i + 1..summaries.len() {
            let (la, a) = &summaries[i];
            let (lb, b) = &summaries[j];
            let shared: Vec<&String> = a.bots.keys().filter(|k| b.bots.contains_key(*k)).collect();
            if shared.len() < 2 {
                println!("{la} vs {lb}: fewer than 2 shared bots, skipped");
                continue;
            }
            let wa: Vec<f64> = shared.iter().map(|k| a.bots[*k].win_rate).collect();
            let wb: Vec<f64> = shared.iter().map(|k| b.bots[*k].win_rate).collect();
            let rho = spearman(&wa, &wb);
            println!("{la} vs {lb}: Spearman rho = {rho:.3} over {} bots", shared.len());
            if shared.len() < 4 {
                println!("  (caveat: rank correlation over {} bots is weak evidence)", shared.len());
            }
        }
    }
}

/// Spearman rank correlation with average ranks for ties.
fn spearman(a: &[f64], b: &[f64]) -> f64 {
    pearson(&ranks(a), &ranks(b))
}

fn ranks(vals: &[f64]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..vals.len()).collect();
    order.sort_by(|&i, &j| vals[i].partial_cmp(&vals[j]).expect("finite"));
    let mut out = vec![0.0; vals.len()];
    let mut i = 0;
    while i < order.len() {
        let mut j = i;
        while j + 1 < order.len() && vals[order[j + 1]] == vals[order[i]] {
            j += 1;
        }
        let avg = (i + j) as f64 / 2.0 + 1.0;
        for &k in &order[i..=j] {
            out[k] = avg;
        }
        i = j + 1;
    }
    out
}

fn pearson(a: &[f64], b: &[f64]) -> f64 {
    let n = a.len() as f64;
    let ma = a.iter().sum::<f64>() / n;
    let mb = b.iter().sum::<f64>() / n;
    let cov: f64 = a.iter().zip(b).map(|(x, y)| (x - ma) * (y - mb)).sum();
    let va: f64 = a.iter().map(|x| (x - ma).powi(2)).sum();
    let vb: f64 = b.iter().map(|y| (y - mb).powi(2)).sum();
    if va == 0.0 || vb == 0.0 {
        return f64::NAN; // a constant ranking has no rank order to correlate
    }
    cov / (va.sqrt() * vb.sqrt())
}
