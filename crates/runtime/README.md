> [!WARNING]
> Work In Progress

This crate provides a single-threaded asynchronous runtime with an I/O driver powered by io_uring.

Example:

```Rust
#![no_std]
#![no_main]

use ::alloc::PageAllocator;

use ::runtime::{Error, Runtime};

::startup::entry!(main);

const O_WRONLY: u32 = 1;
const O_CREAT: u32 = 0o100;
const O_TRUNC: u32 = 0o1000;

fn main() -> Result<(), Error> {
    let mut runtime = Runtime::builder().build(PageAllocator)?;

    runtime.spawn(async |context| -> Result<(), Error> {
        let file = context
            .open_at(c"hello.txt", O_WRONLY | O_CREAT | O_TRUNC, 0o644)?
            .await?;

        file.write(b"Hello, world!\n", 0)?.await?;

        Ok(())
    })?;

    runtime.block()?;

    Ok(())
}
```
