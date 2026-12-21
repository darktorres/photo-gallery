//! The fixtures the client's controller tests share. Each test file that uses them includes this module with `mod common;`
//! (the controller's sub-tests reach it as `super::common`).

mod fixtures;

pub(crate) use fixtures::{ROW_200, controller, folder};
