#![no_std]
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]

pub mod support;

::startup::entry!(run_tests);

use ::alloc::{
    PageAllocator,
    sync::{Arc, Weak},
};

use ::core::{
    alloc::{AllocError, Layout},
    cell::Cell,
    ptr,
};

use ::test::test;

use crate::support::{CountDrops, TestAllocator};

#[test]
fn clone_should_keep_the_same_value_alive_until_the_last_strong_reference_drops() {
    let drops = Cell::new(0);

    let value = Arc::new(CountDrops::new(&drops), PageAllocator).unwrap();

    let clone = Arc::clone(&value);

    assert!(ptr::eq(&*value, &*clone));

    drop(value);

    assert_eq!(drops.get(), 0);

    drop(clone);

    assert_eq!(drops.get(), 1);
}

#[test]
fn upgrade_should_return_a_strong_reference_only_while_the_value_is_alive() {
    let value = Arc::new(31, PageAllocator).unwrap();

    let weak = Arc::downgrade(&value);

    let upgraded = weak.upgrade().unwrap();

    drop(value);

    assert_eq!(*upgraded, 31);

    drop(upgraded);

    assert!(weak.upgrade().is_none());
}

#[test]
fn drop_should_release_the_allocation_and_allocator_after_the_last_weak_reference() {
    let drops = Cell::new(0);

    let deallocations_at_drop = Cell::new(None);

    let allocator = TestAllocator::record_deallocations_on_drop(&deallocations_at_drop);

    let value = Arc::new(CountDrops::new(&drops), allocator).unwrap();

    assert_eq!(Arc::allocator(&value).deallocations(), 0);

    let weak = Arc::downgrade(&value);

    let clone = weak.clone();

    drop(value);

    assert_eq!(drops.get(), 1);

    drop(weak);

    assert_eq!(deallocations_at_drop.get(), None);
    assert!(clone.upgrade().is_none());

    drop(clone);

    assert_eq!(deallocations_at_drop.get(), Some(1));
}

#[test]
fn into_raw_and_from_raw_should_transfer_one_strong_reference() {
    let drops = Cell::new(0);

    let value = Arc::new(CountDrops::new(&drops), PageAllocator).unwrap();

    let ptr = Arc::into_raw(Arc::clone(&value));

    assert!(ptr::eq(ptr, &*value));
    assert_eq!(ptr, Arc::as_ptr(&value));

    drop(value);

    assert_eq!(drops.get(), 0);

    let value = unsafe { Arc::<_, PageAllocator>::from_raw(ptr) };

    assert!(ptr::eq(&*value, ptr));

    drop(value);

    assert_eq!(drops.get(), 1);
}

#[test]
fn clone_from_raw_should_leave_the_original_strong_reference_alive() {
    let drops = Cell::new(0);

    let value = Arc::new(CountDrops::new(&drops), PageAllocator).unwrap();

    let ptr = Arc::into_raw(value);

    let clone = unsafe { Arc::<_, PageAllocator>::clone_from_raw(ptr) };

    assert!(ptr::eq(&*clone, ptr));

    drop(clone);

    assert_eq!(drops.get(), 0);

    drop(unsafe { Arc::<_, PageAllocator>::from_raw(ptr) });

    assert_eq!(drops.get(), 1);
}

#[test]
fn new_should_drop_the_value_when_allocation_fails() {
    let drops = Cell::new(0);

    let allocator = TestAllocator::for_layout(Layout::new::<()>());

    let result = Arc::new(CountDrops::new(&drops), &allocator);

    assert!(matches!(result, Err(AllocError)));
    assert_eq!(drops.get(), 1);
    assert_eq!(allocator.last_deallocated_address(), None);
}

#[test]
fn drop_should_allow_the_value_to_release_its_own_weak_reference() {
    let dropped = Cell::new(false);

    let value = Arc::new(
        OwnsWeak {
            weak: Cell::new(None),
            dropped: &dropped,
        },
        PageAllocator,
    )
    .unwrap();

    value.weak.set(Some(Arc::downgrade(&value)));

    drop(value);

    assert!(dropped.get());
}

struct OwnsWeak<'a> {
    weak: Cell<Option<Weak<Self, PageAllocator>>>,
    dropped: &'a Cell<bool>,
}

impl Drop for OwnsWeak<'_> {
    fn drop(&mut self) {
        let weak = self.weak.take().unwrap();

        assert!(weak.upgrade().is_none());

        drop(weak);

        self.dropped.set(true);
    }
}
