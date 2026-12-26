fn main() {
    let mut acc: i64 = 0;
    for i in 0..100_000_000i64 {
        acc = (acc * 31 + i * 3 + 1) % 1_000_000_007;
    }
    println!("{}", acc);
}
