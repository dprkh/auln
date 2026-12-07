#![no_std]
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]

pub mod support;

::startup::entry!(run_tests);

use ::alloc::{Box, PageAllocator};

use ::core::{
    alloc::{AllocError, Layout},
    cell::Cell,
    ptr::NonNull,
};

use ::test::test;

use crate::support::{CountDrops, TestAllocator};

#[test]
fn new_and_deref_should_preserve_the_supplied_value() {
    let value = Box::new([3, 5, 8], PageAllocator).unwrap();

    assert_eq!(*value, [3, 5, 8]);
}

#[test]
fn deref_mut_should_update_the_boxed_value() {
    let mut value = Box::new([3, 5, 8], PageAllocator).unwrap();

    value[1] = 13;

    assert_eq!(*value, [3, 13, 8]);
}

#[test]
fn new_should_support_aligned_zero_sized_values() {
    #[repr(align(64))]
    struct Aligned;

    let allocator = TestAllocator::for_layout(Layout::new::<Aligned>());

    let value = Box::new(Aligned, &allocator).unwrap();

    let address = NonNull::from_ref(&*value).cast::<u8>();

    assert_eq!(address.align_offset(align_of::<Aligned>()), 0);
}

#[test]
fn drop_should_drop_the_value_once_and_return_its_storage_to_the_supplied_allocator() {
    let drops = Cell::new(0);

    let allocator = TestAllocator::for_layout(Layout::new::<CountDrops<'_>>());

    let value = Box::new(CountDrops::new(&drops), &allocator).unwrap();

    let address = NonNull::from_ref(&*value).cast::<u8>();

    assert_eq!(drops.get(), 0);

    assert_eq!(allocator.last_deallocated_address(), None);

    drop(value);

    assert_eq!(drops.get(), 1);

    assert_eq!(allocator.last_deallocated_address(), Some(address));
}

#[test]
fn new_should_return_an_error_and_drop_the_value_when_allocation_fails() {
    let drops = Cell::new(0);

    let allocator = TestAllocator::for_layout(Layout::new::<()>());

    let result = Box::new(CountDrops::new(&drops), &allocator);

    assert!(matches!(result, Err(AllocError)));

    assert_eq!(drops.get(), 1);

    assert_eq!(allocator.last_deallocated_address(), None);
}
