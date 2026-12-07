## Rust conventions

Heap allocations must use a caller-selected allocator. A type that owns allocated storage must accept an allocator and use that allocator to release the storage. Do not register or use a global allocator.

Put generic parameter bounds in `where` clauses. Add a bound to a struct only when the struct definition requires it. Put bounds needed by an implementation or a single method on that implementation or method.

Write each `expect` message as a complete sentence in ASD-STE100. State the condition that must be true. Start with a capital letter and end with a period.

Maintain consistency in the terms and sentence structure of `expect` messages for the same kind of check.

Use `try_into()` for all numeric casts. Return an error if an integer conversion fails.

When a conversion consumes a wrapper and returns its inner value, implement `Into<T>` on the wrapper. Use `.into()` at the call site.

Use only checked arithmetic. Return an error if a caller-supplied value causes a calculation to fail. If failure means the code violated an internal invariant, panic and state the invariant.

Use consistent names across the codebase. Use the same term for the same concept and the same naming pattern for related items.

Prefer chaining operations with `map`, `and_then`, or similar methods when each result feeds directly into the next step. Use a local variable when its name clarifies the code or when several steps use the same value.

Leave one blank line between consecutive `let` statements.

Keep `Display` output concise. Include only the information needed to identify the value or error.

Start every path that names an external crate with `::`, including paths in imports, types, and expressions. For example, use `::core::error::Error`.

Group imports by crate. Combine imports that share a path prefix in one nested `use` statement. Use separate groups for `super` imports and `crate` imports. Leave one blank line between import groups.

Put each module in its own file. For example, declare `mod request;` in `driver.rs` and define it in `driver/request.rs`. Set visibility on the module declaration to limit access to the callers that need it. Keep implementation details private. Use `pub` for items in the module interface when the module already provides the required access limit.

Place each type definition before its inherent and trait `impl` blocks. For other dependencies within a file, place the item that uses a dependency first. Place callers before their callees.

Compute or fetch a value when it is first needed. Keep that work on the code path that uses the value.

Put unit tests in a `#[cfg(test)]` module. Import `::test::test` and mark each test function with `#[test]`. The crate test harness runs these functions.

Name each test using the pattern `operation_should_expected_behavior`. State the behavior the test verifies. Include the condition when it matters, as in `grow_should_preserve_the_original_allocation_on_failure`. If the test verifies the combined behavior of two operations, join their names with `_and_` before `_should_`.

## Decisions

Store the address from a cloned `Rc` in `user_data`. Convert the clone to a raw pointer only after the submission queue accepts the entry. The clone's strong reference keeps the inputs alive. io_uring returns the address in the completion entry. Reclaim the clone after handling the completion. If clearing the submission queue removes the entry before io_uring consumes it, reclaim the clone at that point.

Dropping the owning `Runtime` requests cancellation and waits for all in-flight operations to finish. Completion handling must reclaim each request's cloned `Rc` to avoid a leak. The wait has no timeout. Document on `Runtime` that callers can exit the process before dropping the `Runtime` to skip the wait.

During `Runtime` shutdown, ignore `EBADR` from `io_uring_enter` and continue draining. If io_uring lost the drain marker completion, shutdown can wait indefinitely.

During normal operation, propagate `EBADR` from `io_uring_enter` to the caller. This error means io_uring lost at least one completion. The caller can decide whether to terminate the process.

A wake from another thread queues the task. Once the executor decides to wait in `io_uring_enter`, it can wait indefinitely if no ring completion arrives.
