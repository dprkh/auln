#![no_std]
#![cfg(all(target_arch = "aarch64", target_os = "linux"))]

pub mod support;

::startup::entry!(run_tests);

use ::alloc::{Box, PageAllocator};

use ::core::{
    alloc::{Allocator, Layout},
    ptr,
};

use ::startup::page_size;

use ::test::test;

#[test]
fn allocate_zeroed_should_return_zeroed_memory_with_the_requested_size_and_alignment() {
    let page_size = page_size().unwrap().get();

    let size = page_size.checked_add(1).unwrap();

    let alignment = page_size.checked_mul(8).unwrap();

    let layout = Layout::from_size_align(size, alignment).unwrap();

    let mut allocation = PageAllocator.allocate_zeroed(layout).unwrap();

    assert_eq!(allocation.len(), size);

    assert_eq!(allocation.cast::<u8>().align_offset(alignment), 0);

    unsafe {
        let bytes = allocation.as_mut();

        assert!(bytes.iter().all(|&byte| byte == 0));

        bytes.fill(0xa5);

        assert_eq!(bytes[page_size], 0xa5);

        PageAllocator.deallocate(allocation.cast(), layout);
    }
}

#[test]
fn deallocate_should_unmap_the_page() {
    let allocation = Box::new(0u8, PageAllocator).unwrap();

    let address = ptr::from_ref(&*allocation);

    assert_eq!(support::is_page_mapped(address), Ok(true));

    drop(allocation);

    assert_eq!(support::is_page_mapped(address), Ok(false));
}

#[test]
fn grow_zeroed_and_shrink_should_zero_new_bytes_and_restore_the_zero_sized_layout() {
    let empty = Layout::from_size_align(0, 64).unwrap();

    let nonempty = Layout::new::<[u8; 64]>();

    let allocation = PageAllocator.allocate(empty).unwrap();

    assert_eq!(allocation.len(), 0);

    assert_eq!(allocation.cast::<u8>().align_offset(empty.align()), 0);

    unsafe {
        let allocation = PageAllocator
            .grow_zeroed(allocation.cast(), empty, nonempty)
            .unwrap();

        assert_eq!(allocation.as_ref(), &[0; 64]);

        let allocation = PageAllocator
            .shrink(allocation.cast(), nonempty, empty)
            .unwrap();

        assert_eq!(allocation.len(), 0);

        assert_eq!(allocation.cast::<u8>().align_offset(empty.align()), 0);

        PageAllocator.deallocate(allocation.cast(), empty);
    }
}

#[test]
fn grow_zeroed_should_preserve_existing_bytes_and_zero_new_bytes_within_a_page() {
    let initial = Layout::new::<[u8; 64]>();

    check_zeroed_growth(initial, Layout::new::<[u8; 16]>(), initial);
}

#[test]
fn grow_zeroed_should_preserve_existing_bytes_and_zero_new_bytes_across_pages() {
    let page_size = page_size().unwrap().get();

    let initial = Layout::from_size_align(page_size, 1).unwrap();

    let final_layout = Layout::from_size_align(page_size.checked_add(1).unwrap(), 1).unwrap();

    check_zeroed_growth(initial, Layout::new::<u8>(), final_layout);
}

#[test]
fn grow_and_shrink_should_preserve_existing_bytes_and_meet_the_requested_alignment_across_pages() {
    let page_size = page_size().unwrap().get();

    let small = Layout::from_size_align(page_size, 1).unwrap();

    let large = Layout::from_size_align(
        page_size.checked_add(1).unwrap(),
        page_size.checked_mul(4).unwrap(),
    )
    .unwrap();

    let allocation = PageAllocator.allocate(small).unwrap();

    unsafe {
        allocation.cast::<u8>().write_bytes(0xa5, small.size());

        let allocation = PageAllocator.grow(allocation.cast(), small, large).unwrap();

        assert_eq!(allocation.len(), large.size());

        assert_eq!(allocation.cast::<u8>().align_offset(large.align()), 0);

        allocation.cast::<u8>().add(page_size).write(0x5a);

        assert!(
            allocation.as_ref()[..page_size]
                .iter()
                .all(|&byte| byte == 0xa5)
        );

        let allocation = PageAllocator
            .shrink(allocation.cast(), large, small)
            .unwrap();

        assert_eq!(allocation.len(), small.size());

        assert!(allocation.as_ref().iter().all(|&byte| byte == 0xa5));

        PageAllocator.deallocate(allocation.cast(), small);
    }
}

#[test]
fn grow_should_preserve_the_original_allocation_on_failure() {
    let small = Layout::new::<u8>();

    let too_large = Layout::from_size_align(isize::MAX.try_into().unwrap(), 1).unwrap();

    let allocation = PageAllocator.allocate(small).unwrap();

    unsafe {
        allocation.cast::<u8>().write(0xa5);

        assert!(
            PageAllocator
                .grow(allocation.cast(), small, too_large)
                .is_err()
        );

        assert_eq!(allocation.as_ref(), &[0xa5]);

        PageAllocator.deallocate(allocation.cast(), small);
    }
}

fn check_zeroed_growth(initial: Layout, retained: Layout, final_layout: Layout) {
    let mut allocation = PageAllocator.allocate_zeroed(initial).unwrap();

    unsafe {
        allocation.as_mut().fill(0xa5);

        let allocation = PageAllocator
            .shrink(allocation.cast(), initial, retained)
            .unwrap();

        let allocation = PageAllocator
            .grow_zeroed(allocation.cast(), retained, final_layout)
            .unwrap();

        assert_eq!(allocation.len(), final_layout.size());

        let (prefix, suffix) = allocation.as_ref().split_at(retained.size());

        assert!(prefix.iter().all(|&byte| byte == 0xa5));

        assert!(suffix.iter().all(|&byte| byte == 0));

        PageAllocator.deallocate(allocation.cast(), final_layout);
    }
}
