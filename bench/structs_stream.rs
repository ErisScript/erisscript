#[derive(Clone, Copy)]
struct Vec3 { x: f64, y: f64, z: f64 }
fn main() {
    let n = 100_000usize;
    let mut a: Vec<Vec3> = (0..n)
        .map(|i| Vec3 { x: (i % 13) as f64, y: (i % 7) as f64, z: (i % 5) as f64 })
        .collect();
    for _ in 0..100 {
        for v in a.iter_mut() {
            v.x += 0.5;
            v.y += 0.25;
            v.z += 0.125;
        }
    }
    let total: f64 = a.iter().map(|v| v.x + v.y + v.z).sum();
    println!("{}", total);
}
