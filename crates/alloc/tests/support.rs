use ::alloc::PageAllocator;

use ::core::{
    alloc::{AllocError, Allocator, Layout},
    cell::Cell,
    ptr::NonNull,
};

use ::os::{Error, mm::mincore};

pub fn is_page_mapped(address: *const u8) -> Result<bool, Error> {
    let mut residency = 0;

    match unsafe { mincore(address, 1, &mut residency) } {
        Ok(()) => Ok(true),
        Err(error) if error.is_out_of_memory() => Ok(false),
        Err(error) => Err(error),
    }
}

pub struct TestAllocator<'a> {
    expected_layout: Option<Layout>,
    last_deallocated_address: Cell<Option<NonNull<u8>>>,
    deallocations: Cell<usize>,
    deallocations_at_drop: Option<&'a Cell<Option<usize>>>,
}

impl<'a> TestAllocator<'a> {
    pub fn for_layout(expected_layout: Layout) -> Self {
        Self::new(Some(expected_layout), None)
    }

    pub fn record_deallocations_on_drop(count: &'a Cell<Option<usize>>) -> Self {
        Self::new(None, Some(count))
    }

    pub fn last_deallocated_address(&self) -> Option<NonNull<u8>> {
        self.last_deallocated_address.get()
    }

    pub fn deallocations(&self) -> usize {
        self.deallocations.get()
    }

    fn new(
        expected_layout: Option<Layout>,
        deallocations_at_drop: Option<&'a Cell<Option<usize>>>,
    ) -> Self {
        Self {
            expected_layout,
            last_deallocated_address: Cell::new(None),
            deallocations: Cell::new(0),
            deallocations_at_drop,
        }
    }

    fn accepts_layout(&self, layout: Layout) -> bool {
        self.expected_layout
            .is_none_or(|expected| layout == expected)
    }
}

unsafe impl Allocator for TestAllocator<'_> {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        if self.accepts_layout(layout) {
            PageAllocator.allocate(layout)
        } else {
            Err(AllocError)
        }
    }

    unsafe fn deallocate(&self, address: NonNull<u8>, layout: Layout) {
        assert!(
            self.accepts_layout(layout),
            "Expected {:?}, got {layout:?}.",
            self.expected_layout
        );

        unsafe { PageAllocator.deallocate(address, layout) };

        self.last_deallocated_address.set(Some(address));
        self.deallocations.update(increment);
    }
}

impl Drop for TestAllocator<'_> {
    fn drop(&mut self) {
        if let Some(count) = self.deallocations_at_drop {
            assert!(count.replace(Some(self.deallocations())).is_none());
        }
    }
}

#[derive(Debug)]
pub struct CountDrops<'a> {
    count: &'a Cell<usize>,
}

impl<'a> CountDrops<'a> {
    pub fn new(count: &'a Cell<usize>) -> Self {
        Self { count }
    }
}

impl Drop for CountDrops<'_> {
    fn drop(&mut self) {
        self.count.update(increment);
    }
}

fn increment(count: usize) -> usize {
    count
        .checked_add(1)
        .expect("The count must fit in usize after the increment.")
}
