//! **1Password…**: signs in once, shows what will happen before anything does, and afterwards how things are. Package 10.
//!
//! One window with a page for each [`Now`](doma_keys::one_password::Now): the sign-in, the second factor, the numbers of the first time with
//! **Start**, how things are with the vaults and what stays different, and the question about many at once. All of it comes from
//! `Request::OnePassword`, and it asks again at each `Event::Changed`. **Nobody has written it yet.**

use crate::part::Part;

pub fn open() -> Option<Box<dyn Part>> {
    None
}
