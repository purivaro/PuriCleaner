//! Lists the other disks the app would offer: cargo run --release --example volumes
fn main() {
    for _ in 0..3 {
        let t0 = std::time::Instant::now();
        let v = puri_core::volumes::list();
        println!("{:?}  {:?}", t0.elapsed(), v.iter().map(|v| &v.name).collect::<Vec<_>>());
    }
}
