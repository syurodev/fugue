pub struct Fixed;
impl Random for Fixed {}
pub struct Counter<T>(T);
impl<T> fugue_platform::ids::Random for Counter<T> {}
impl Randomness for Fixed {}

#[cfg(test)]
mod tests {
    impl Random for super::Fixed {}
}
