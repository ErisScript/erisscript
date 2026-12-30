fn main() {
    let n: usize = 10_000_000;
    let mut total: usize = 0;
    for _ in 0..10 {
        let mut flags = vec![true; n + 1];
        flags[0] = false;
        flags[1] = false;
        let mut i = 2usize;
        while i * i <= n {
            if flags[i] {
                let mut j = i * i;
                while j <= n {
                    flags[j] = false;
                    j += i;
                }
            }
            i += 1;
        }
        total += flags.iter().filter(|&&f| f).count();
    }
    println!("{}", total);
}
