use ::core::{
    alloc::{AllocError, Allocator, Layout},
    mem::MaybeUninit,
    ops::{Deref, DerefMut},
    ptr::NonNull,
    slice,
};

pub struct Vec<T, A>
where
    A: Allocator,
{
    ptr: NonNull<T>,
    len: usize,
    capacity: usize,
    layout: Layout,
    allocator: A,
}

impl<T, A> Vec<T, A>
where
    A: Allocator,
{
    pub fn new(allocator: A) -> Self {
        Self {
            ptr: NonNull::dangling(),
            len: 0,
            capacity: if size_of::<T>() == 0 { usize::MAX } else { 0 },
            layout: Layout::new::<[T; 0]>(),
            allocator,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn push(&mut self, value: T) -> Result<(), T> {
        if self.reserve(1).is_err() {
            return Err(value);
        }

        unsafe { self.ptr.add(self.len).write(value) };

        self.len = self
            .len
            .checked_add(1)
            .expect("The element must fit in the reserved capacity.");

        Ok(())
    }

    pub fn swap_remove(&mut self, index: usize) -> T {
        assert!(
            index < self.len,
            "The index must identify a vector element."
        );

        let last = self
            .len
            .checked_sub(1)
            .expect("The vector must contain an element.");

        self.swap(index, last);

        self.len = last;

        unsafe { self.ptr.add(last).read() }
    }

    pub fn reserve(&mut self, additional: usize) -> Result<(), AllocError> {
        let required = self.len.checked_add(additional).ok_or(AllocError)?;

        if required <= self.capacity {
            return Ok(());
        }

        let capacity = self
            .capacity
            .max(2)
            .checked_mul(2)
            .ok_or(AllocError)?
            .max(required);

        let layout = Layout::array::<T>(capacity).map_err(|_| AllocError)?;

        let ptr = if self.capacity == 0 {
            self.allocator.allocate(layout)?
        } else {
            unsafe { self.allocator.grow(self.ptr.cast(), self.layout, layout) }?
        };

        self.ptr = ptr.cast();
        self.layout = layout;
        self.capacity = capacity;

        Ok(())
    }

    pub(crate) fn spare_capacity_mut(&mut self) -> &mut [MaybeUninit<T>] {
        let len = self
            .capacity
            .checked_sub(self.len)
            .expect("The length must fit in the vector capacity.");

        unsafe { slice::from_raw_parts_mut(self.ptr.add(self.len).cast().as_ptr(), len) }
    }
}

impl<T, A> Deref for Vec<T, A>
where
    A: Allocator,
{
    type Target = [T];

    fn deref(&self) -> &[T] {
        unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl<T, A> DerefMut for Vec<T, A>
where
    A: Allocator,
{
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl<T, A> Drop for Vec<T, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        let elements = NonNull::slice_from_raw_parts(self.ptr, self.len);

        unsafe { elements.drop_in_place() };

        if self.layout.size() > 0 {
            unsafe { self.allocator.deallocate(self.ptr.cast(), self.layout) };
        }
    }
}
