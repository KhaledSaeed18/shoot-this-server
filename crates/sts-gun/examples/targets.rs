//! Shows how much of a small process can be hit.

use sts_gun::{Gun, Part};

fn main() -> std::io::Result<()> {
    let mut gun = Gun::new()?;
    let start = std::time::Instant::now();
    gun.aim()?;
    println!("Found in {:?}", start.elapsed());
    for part in [Part::Data, Part::Program] {
        let total: usize = gun.targets(part).map(ExactSizeIterator::len).sum();
        println!("{part:?}: {} KiB in {} places", total / 1024, gun.targets(part).count());
    }
    Ok(())
}
