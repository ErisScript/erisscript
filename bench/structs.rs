#[derive(Clone, Copy)]
struct Vec3 { x: f64, y: f64, z: f64 }

fn main() {
    let mut a = vec![Vec3 { x: 1.0, y: 2.0, z: 3.0 }; 10];
    for _ in 0..50_000_000 {
        for v in a.iter_mut() {
            v.x += 0.5;
            v.y += 0.25;
            v.z += 0.125;
        }
    }
    let total: f64 = a.iter().map(|v| v.x + v.y + v.z).sum();
    println!("{}", total);
}
