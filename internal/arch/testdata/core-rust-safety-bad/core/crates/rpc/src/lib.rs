pub fn f(x: Option<i32>) -> i32 {
    unsafe { 1 }
    let _ = x.unwrap();
    x.expect("bad")
}
#[cfg(test)]
mod tests {
    #[test]
    fn ok_in_test() {
        let _ = Some(1).unwrap();
    }
}
pub fn after_test_module(x: Option<i32>) -> i32 {
    x.unwrap()
}
