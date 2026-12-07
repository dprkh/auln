#![no_std]
#![cfg_attr(not(test), feature(custom_test_frameworks))]

#[cfg(test)]
extern crate self as test;

#[cfg(test)]
::startup::entry!(run_tests);

use ::core::any::type_name;

use ::os::io::{STDERR_FILENO, write_all};

pub use ::core::prelude::rust_2024::test_case as test;

pub fn run(tests: &[&dyn TestCase]) {
    for test in tests {
        test.run();
    }
}

pub trait TestCase {
    fn run(&self);
}

impl<F> TestCase for F
where
    F: Fn(),
{
    fn run(&self) {
        print(type_name::<F>().as_bytes());
        print(b" ... ");
        self();
        print(b"ok\n");
    }
}

fn print(bytes: &[u8]) {
    let _ = write_all(STDERR_FILENO, bytes);
}
