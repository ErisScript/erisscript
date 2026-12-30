fn main() {
    let piece = "abcdefghijklmnop";
    let mut total_len: usize = 0;
    let mut total_parts: usize = 0;
    let mut all_ok = true;
    for _ in 0..300 {
        let mut s = String::new();
        for _ in 0..50_000 {
            s.push_str(piece);
        }
        total_len += s.len();
        let parts: Vec<&str> = s.split('e').collect();
        total_parts += parts.len();
        let joined = parts.join("e");
        if joined != s { all_ok = false; }
    }
    println!("{}", total_len);
    println!("{}", total_parts);
    println!("{}", all_ok);
}
