//! The little statistics the reports need.

use sts_core::Rng;

/// The 95% Wilson interval for `hits` out of `n`. It stays sensible at zero.
pub fn wilson(hits: u64, n: u64) -> (f64, f64) {
    const Z: f64 = 1.959_964;
    let (n, p) = (n as f64, hits as f64 / n as f64);
    let centre = p + Z * Z / (2.0 * n);
    let spread = Z * (p * (1.0 - p) / n + Z * Z / (4.0 * n * n)).sqrt();
    let scale = 1.0 + Z * Z / n;
    (((centre - spread) / scale).max(0.0), ((centre + spread) / scale).min(1.0))
}

/// Mean and half-width of its 95% interval.
pub fn mean(values: &[f64]) -> (f64, f64) {
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (n - 1.0);
    (mean, 1.96 * (variance / n).sqrt())
}

/// How many random events happen in a period that sees `rate` on average.
pub fn poisson(rng: &mut Rng, rate: f64) -> u64 {
    let limit = (-rate).exp();
    let mut product = 1.0;
    let mut count = 0;
    loop {
        product *= (rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64;
        if product <= limit {
            return count;
        }
        count += 1;
    }
}

/// Runs `job(0..count)` on every core and returns the results in order.
pub fn in_parallel<T: Send>(count: u64, job: impl Fn(u64) -> T + Sync) -> Vec<T> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u64);
    let mut parts: Vec<Vec<(u64, T)>> = std::thread::scope(|scope| {
        let job = &job;
        let workers: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    (t..count).step_by(threads as usize).map(|i| (i, job(i))).collect()
                })
            })
            .collect();
        workers.into_iter().map(|w| w.join().expect("a trial panicked")).collect()
    });
    let mut all: Vec<_> = parts.drain(..).flatten().collect();
    all.sort_by_key(|(i, _)| *i);
    all.into_iter().map(|(_, value)| value).collect()
}

/// An independent generator for trial `i` of an experiment.
pub fn trial_rng(seed: u64, i: u64) -> Rng {
    Rng::new(Rng::new(seed).next_u64().wrapping_add(i))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wilson_matches_known_values() {
        let (low, high) = wilson(0, 10_000);
        assert!(low == 0.0 && (high - 0.000_384).abs() < 1e-6, "{high}");
        let (low, high) = wilson(50, 100);
        assert!((low - 0.403_8).abs() < 1e-3 && (high - 0.596_2).abs() < 1e-3);
    }

    #[test]
    fn poisson_has_the_right_mean_and_spread() {
        let mut rng = Rng::new(5);
        let values: Vec<f64> = (0..50_000).map(|_| poisson(&mut rng, 3.0) as f64).collect();
        let (average, _) = mean(&values);
        let variance = values.iter().map(|v| (v - average).powi(2)).sum::<f64>() / 50_000.0;
        assert!((average - 3.0).abs() < 0.05 && (variance - 3.0).abs() < 0.1);
    }

    #[test]
    fn parallel_results_keep_their_order() {
        assert_eq!(in_parallel(1000, |i| i * i), (0..1000).map(|i| i * i).collect::<Vec<_>>());
    }
}
