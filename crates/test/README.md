The workspace test harness runs unit and integration tests on AArch64 Linux with `target.json`.
The workspace config sets the test runner for AArch64 Linux test builds. Each
library needs the `test` and `startup` crates during tests. An AArch64 Linux
library connects startup to the generated test harness in its crate root.

```rust
#[cfg(test)]
::startup::entry!(run_tests);
```

In a `#[cfg(test)]` module, import `::test::test` and mark each test function
with `#[test]`. The compiler collects the functions. The harness prints each
test name before it runs. A failed assertion ends the test binary with exit
status 101.

Run the allocator tests from the workspace root.

```sh
cargo test -p alloc --test page_allocator
```

Cargo runs the executable directly on AArch64 Linux. On macOS, the target runner
runs the executable in a Docker container built from `scratch`.
