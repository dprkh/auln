This crate provides the startup code for running a Rust program without relying on CRT.

Example:

```Rust
#![no_std]
#![no_main]

use ::os::{
    Error,
    io::{STDERR_FILENO, write_all},
};

::startup::entry!(main);

fn main() -> Result<(), Error> {
    write_all(STDERR_FILENO, b"Hello, World!")?;

    Ok(())
}
```
