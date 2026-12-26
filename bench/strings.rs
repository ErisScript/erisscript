fn main() {
    let piece = "abcdefghijklmnop";
    let mut s = String::new();
    for _ in 0..50_000 {
        s.push_str(piece);
    }
    println!("{}", s.len());
    let parts: Vec<&str> = s.split('e').collect();
    println!("{}", parts.len());
    let joined = parts.join("e");
    println!("{}", joined == s);
}
