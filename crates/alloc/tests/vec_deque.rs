#![no_std]
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]

pub mod support;

::startup::entry!(run_tests);

use ::alloc::{PageAllocator, VecDeque};

use ::core::{alloc::Layout, cell::Cell};

use ::test::test;

use crate::support::{CountDrops, TestAllocator};

#[test]
fn push_back_and_pop_front_should_preserve_order_across_wraparound_and_growth() {
    let mut queue = VecDeque::new(PageAllocator);

    for value in 0..4 {
        queue.push_back(value).unwrap();
    }
    for value in 0..2 {
        assert_eq!(queue.pop_front(), Some(value));
    }
    for value in 4..16 {
        queue.push_back(value).unwrap();
    }
    for value in 2..16 {
        assert_eq!(queue.pop_front(), Some(value));
    }
    assert!(queue.is_empty());
    assert_eq!(queue.pop_front(), None);
}

#[test]
fn push_back_should_preserve_wrapped_elements_when_growth_fails() {
    let allocator = TestAllocator::for_layout(Layout::new::<[u32; 4]>());

    let mut queue = VecDeque::new(&allocator);
    for value in 0..4u32 {
        queue.push_back(value).unwrap();
    }
    assert_eq!(queue.pop_front(), Some(0));
    queue.push_back(4).unwrap();
    assert_eq!(queue.push_back(5), Err(5));
    for value in 1..5 {
        assert_eq!(queue.pop_front(), Some(value));
    }
}

#[test]
fn push_back_within_capacity_should_return_the_value_when_reserved_slots_are_full() {
    let mut queue = VecDeque::new(PageAllocator);
    queue.reserve(7).unwrap();

    let capacity = queue.capacity();
    for value in 0..capacity {
        queue.push_back_within_capacity(value).unwrap();
    }
    assert_eq!(queue.push_back_within_capacity(capacity), Err(capacity));
    assert_eq!(queue.capacity(), capacity);
    assert_eq!(queue.pop_front(), Some(0));
    queue.push_back_within_capacity(capacity).unwrap();
    for value in 1..=capacity {
        assert_eq!(queue.pop_front(), Some(value));
    }
}

#[test]
fn drop_should_release_each_remaining_element_once_after_wraparound() {
    let drops = [const { Cell::new(0) }; 6];

    let mut queue = VecDeque::new(PageAllocator);
    for count in &drops[..4] {
        queue.push_back(CountDrops::new(count)).unwrap();
    }
    drop(queue.pop_front().unwrap());
    drop(queue.pop_front().unwrap());
    for count in &drops[4..] {
        queue.push_back(CountDrops::new(count)).unwrap();
    }
    assert!(drops[..2].iter().all(|count| count.get() == 1));
    assert!(drops[2..].iter().all(|count| count.get() == 0));
    drop(queue);
    assert!(drops.iter().all(|count| count.get() == 1));
}

#[test]
fn reserve_should_return_an_error_on_overflow_and_preserve_zero_sized_elements() {
    let allocator = TestAllocator::for_layout(Layout::new::<u8>());

    let mut queue = VecDeque::new(&allocator);
    queue.push_back(()).unwrap();
    assert!(queue.reserve(usize::MAX).is_err());
    assert_eq!(queue.pop_front(), Some(()));
    assert_eq!(queue.pop_front(), None);
    assert_eq!(allocator.deallocations(), 0);
}
