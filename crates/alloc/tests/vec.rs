#![no_std]
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]

pub mod support;

::startup::entry!(run_tests);

use ::alloc::{PageAllocator, Vec};

use ::core::{alloc::Layout, cell::Cell, ptr::NonNull};

use ::test::test;

use crate::support::{CountDrops, TestAllocator};

#[test]
fn push_should_preserve_element_order_across_growth() {
    let mut values = Vec::new(PageAllocator);

    assert!(values.is_empty());

    for value in 0..32 {
        values.push(value).unwrap();
    }

    assert!(values.iter().copied().eq(0..32));
}

#[test]
fn deref_mut_should_allow_changes_to_elements() {
    let mut values = Vec::new(PageAllocator);

    values.push(3).unwrap();

    values.push(5).unwrap();

    values[1] = 8;

    assert_eq!(&*values, &[3, 8]);
}

#[test]
fn push_should_return_the_value_when_the_first_allocation_fails() {
    let allocator = TestAllocator::for_layout(Layout::new::<()>());

    let mut values = Vec::new(&allocator);

    assert_eq!(values.push(7u32), Err(7));

    assert!(values.is_empty());

    assert_eq!(allocator.last_deallocated_address(), None);
}

#[test]
fn push_should_return_the_value_and_preserve_existing_elements_when_growth_fails() {
    let allocator = TestAllocator::for_layout(Layout::new::<[u32; 4]>());

    let mut values = Vec::new(&allocator);

    for value in 0..4u32 {
        values.push(value).unwrap();
    }

    assert_eq!(values.push(4), Err(4));

    assert_eq!(&*values, &[0, 1, 2, 3]);
}

#[test]
fn push_should_support_aligned_zero_sized_elements_without_allocating() {
    #[repr(align(64))]
    struct Aligned;

    let allocator = TestAllocator::for_layout(Layout::new::<u8>());

    let mut values = Vec::new(&allocator);

    for _ in 0..16 {
        assert!(values.push(Aligned).is_ok());
    }

    assert_eq!(values.len(), 16);

    assert_eq!(values.as_ptr().align_offset(align_of::<Aligned>()), 0);

    drop(values);

    assert_eq!(allocator.last_deallocated_address(), None);
}

#[test]
fn drop_should_drop_each_element_once() {
    let drops = [const { Cell::new(0) }; 6];

    let mut values = Vec::new(PageAllocator);

    for count in &drops {
        values.push(CountDrops::new(count)).unwrap();
    }

    assert!(drops.iter().all(|count| count.get() == 0));

    drop(values);

    assert!(drops.iter().all(|count| count.get() == 1));
}

#[test]
fn drop_should_return_storage_to_the_supplied_allocator() {
    let allocator = TestAllocator::for_layout(Layout::new::<[u8; 4]>());

    let mut values = Vec::new(&allocator);

    values.push(3u8).unwrap();

    let address = NonNull::from_ref(&values[0]);

    drop(values);

    assert_eq!(allocator.last_deallocated_address(), Some(address));
}

#[test]
fn swap_remove_should_move_the_last_element_and_transfer_ownership_of_the_removed_value() {
    let drops = [const { Cell::new(0) }; 3];

    let mut values = Vec::new(PageAllocator);
    for (index, count) in drops.iter().enumerate() {
        values.push((index, CountDrops::new(count))).unwrap();
    }

    let removed = values.swap_remove(0);
    assert_eq!(removed.0, 0);
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].0, 2);
    assert_eq!(values[1].0, 1);
    drop(values.swap_remove(1));
    drop(values);
    assert_eq!(drops[0].get(), 0);
    drop(removed);
    assert!(drops.iter().all(|count| count.get() == 1));
}
