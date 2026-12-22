//! Shows how much of a small process can be hit.
fn main() -> std::io::Result<()> {
    let start = std::time::Instant::now();
    let targets = sts_gun::targets()?;
    let total: usize = targets.iter().map(|r| r.len()).sum();
    println!("{} KiB in {} places, found in {:?}", total / 1024, targets.len(), start.elapsed());
    for range in targets {
        println!("{:#014x} {:6} KiB", range.start, range.len() / 1024);
    }
    Ok(())
}
