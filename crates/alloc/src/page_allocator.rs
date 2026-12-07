use ::core::{
    alloc::{AllocError, Allocator, Layout},
    mem,
    ptr::NonNull,
};

use ::os::mm::{mmap, mremap, munmap};

use ::startup::page_size;

#[derive(Clone, Copy, Default)]
pub struct PageAllocator;

unsafe impl Allocator for PageAllocator {
    fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        let address = if layout.size() == 0 {
            layout.dangling_ptr()
        } else {
            Self::map(layout)?
        };

        Ok(NonNull::slice_from_raw_parts(address, layout.size()))
    }

    fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
        self.allocate(layout)
    }

    unsafe fn deallocate(&self, address: NonNull<u8>, layout: Layout) {
        if layout.size() > 0 {
            let _ = unsafe { munmap(address.as_ptr(), layout.size()) };
        }
    }

    unsafe fn grow(
        &self,
        address: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        unsafe { self.resize(address, old_layout, new_layout, false) }
    }

    unsafe fn grow_zeroed(
        &self,
        address: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        unsafe { self.resize(address, old_layout, new_layout, true) }
    }

    unsafe fn shrink(
        &self,
        address: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
    ) -> Result<NonNull<[u8]>, AllocError> {
        unsafe { self.resize(address, old_layout, new_layout, false) }
    }
}

impl PageAllocator {
    fn map(layout: Layout) -> Result<NonNull<u8>, AllocError> {
        let page_size = page_size().ok_or(AllocError)?.get();

        let padding = layout
            .align()
            .max(page_size)
            .checked_sub(page_size)
            .expect("The mapping alignment must be at least the page size.");

        let allocation_length = layout
            .size()
            .checked_next_multiple_of(page_size)
            .ok_or(AllocError)?;

        let mapping_length = padding.checked_add(allocation_length).ok_or(AllocError)?;

        let mut mapping = Mapping {
            start: mmap(mapping_length).map_err(|_| AllocError)?,
            length: mapping_length,
        };

        let mapping_start = NonNull::new(mapping.start).ok_or(AllocError)?;

        let prefix = mapping_start.align_offset(layout.align());

        if prefix == usize::MAX {
            return Err(AllocError);
        }

        let allocation_start = mapping_start.map_addr(|address| {
            address
                .checked_add(prefix)
                .expect("The allocation start address must fit in usize.")
        });

        if prefix > 0 {
            let remaining_length = mapping
                .length
                .checked_sub(prefix)
                .expect("The mapping must contain the alignment prefix.");

            unsafe { munmap(mapping_start.as_ptr(), prefix) }.map_err(|_| AllocError)?;

            mapping.start = allocation_start.as_ptr();
            mapping.length = remaining_length;
        }

        let suffix = mapping
            .length
            .checked_sub(allocation_length)
            .expect("The remaining mapping must contain the allocation.");

        if suffix > 0 {
            let suffix_start = allocation_start.map_addr(|address| {
                address
                    .checked_add(allocation_length)
                    .expect("The suffix start address must fit in usize.")
            });

            unsafe { munmap(suffix_start.as_ptr(), suffix) }.map_err(|_| AllocError)?;
        }

        mem::forget(mapping);

        Ok(allocation_start)
    }

    unsafe fn resize(
        &self,
        allocation_start: NonNull<u8>,
        old_layout: Layout,
        new_layout: Layout,
        zero_new_bytes: bool,
    ) -> Result<NonNull<[u8]>, AllocError> {
        let old_size = old_layout.size();

        let new_size = new_layout.size();

        if old_size > 0 && new_size > 0 && allocation_start.align_offset(new_layout.align()) == 0 {
            let page_size = page_size().ok_or(AllocError)?.get();

            let old_allocation_length = old_size
                .checked_next_multiple_of(page_size)
                .ok_or(AllocError)?;

            let new_allocation_length = new_size
                .checked_next_multiple_of(page_size)
                .ok_or(AllocError)?;

            let bytes_to_zero = if zero_new_bytes {
                old_allocation_length
                    .min(new_size)
                    .checked_sub(old_size)
                    .expect("The old allocation length and the new size must each be at least the old size.")
            } else {
                0
            };

            let resized_start = if old_allocation_length == new_allocation_length {
                Some(allocation_start)
            } else {
                unsafe {
                    mremap(
                        allocation_start.as_ptr(),
                        old_allocation_length,
                        new_allocation_length,
                        false,
                    )
                }
                .ok()
                .and_then(NonNull::new)
            };

            if let Some(resized_start) = resized_start {
                if bytes_to_zero > 0 {
                    unsafe {
                        resized_start
                            .as_ptr()
                            .add(old_size)
                            .write_bytes(0, bytes_to_zero)
                    };
                }

                return Ok(NonNull::slice_from_raw_parts(resized_start, new_size));
            }
        }

        let replacement = self.allocate(new_layout)?;

        let bytes_to_copy = old_size.min(new_size);

        unsafe {
            allocation_start
                .as_ptr()
                .copy_to_nonoverlapping(replacement.cast::<u8>().as_ptr(), bytes_to_copy)
        };

        unsafe { self.deallocate(allocation_start, old_layout) };

        Ok(replacement)
    }
}

struct Mapping {
    start: *mut u8,
    length: usize,
}

impl Drop for Mapping {
    fn drop(&mut self) {
        let _ = unsafe { munmap(self.start, self.length) };
    }
}
