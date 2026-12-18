// Attribute forms the rule must catch.

#[expect(clippy::unwrap_used)]
fn a() {}


#[allow(
    clippy::expect_used,
)]
fn b() {}

#[cfg_attr(test, allow(clippy::todo))]
fn c() {}

#[allow(warnings)]
fn d() {}

#[allow(clippy::all)]
fn e() {}

// A comment does not rescue an allow on a module.
#[allow(clippy::restriction)]
mod m {}
