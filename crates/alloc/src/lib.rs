#![no_std]

pub mod boxed;
pub mod rc;
#[cfg(target_has_atomic = "ptr")]
pub mod sync;
pub mod vec;
pub mod vec_deque;

#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
pub mod page_allocator;

pub use self::{boxed::Box, rc::Rc, vec::Vec, vec_deque::VecDeque};

#[cfg(target_has_atomic = "ptr")]
pub use self::sync::Arc;

#[cfg(all(target_arch = "aarch64", target_os = "linux"))]
pub use self::page_allocator::PageAllocator;
