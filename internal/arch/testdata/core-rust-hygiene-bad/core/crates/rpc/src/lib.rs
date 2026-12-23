pub fn bad_prod() {
    std::thread::sleep(std::time::Duration::from_millis(1));
    panic!("boom");
    println!("nope");
    eprintln!("nope");
    print!("nope");
}

#[cfg(test)]
mod tests {
    #[test]
    fn ok_in_test() {
        std::thread::sleep(std::time::Duration::from_millis(1));
        panic!("ok in test");
        println!("ok in test");
        eprintln!("ok in test");
    }
}

pub fn after_test() {
    panic!("boom again");
}
