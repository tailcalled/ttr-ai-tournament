//! Which games get played: lineups (bot multisets over seats) and their
//! paired seat rotations.

/// Nondecreasing index multisets of size `seats` over a pool of `pool` bots,
/// excluding pure mirrors (every seat the same bot): those carry no ranking
/// signal and waste the game budget.
pub fn melee_lineups(pool: usize, seats: usize) -> Vec<Vec<usize>> {
    fn rec(pool: usize, seats: usize, start: usize, cur: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
        if cur.len() == seats {
            if cur.iter().any(|&b| b != cur[0]) {
                out.push(cur.clone());
            }
            return;
        }
        for b in start..pool {
            cur.push(b);
            rec(pool, seats, b, cur, out);
            cur.pop();
        }
    }
    let mut out = Vec::new();
    rec(pool, seats, 0, &mut Vec::with_capacity(seats), &mut out);
    out
}

/// All unordered pairs of distinct bots.
pub fn duel_lineups(pool: usize) -> Vec<Vec<usize>> {
    (0..pool)
        .flat_map(|i| (i + 1..pool).map(move |j| vec![i, j]))
        .collect()
}

/// The distinct cyclic rotations of a lineup. Played with the same game seed
/// they cancel seat and draw luck; rotations that coincide (lineups with
/// repeated bots) would replay a bit-identical game and are dropped.
pub fn rotations(lineup: &[usize]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for k in 0..lineup.len() {
        let rot: Vec<usize> = (0..lineup.len())
            .map(|i| lineup[(i + k) % lineup.len()])
            .collect();
        if !out.contains(&rot) {
            out.push(rot);
        }
    }
    out
}
