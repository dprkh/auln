use ::core::{
    alloc::{AllocError, Allocator, Layout},
    ops::{Deref, DerefMut},
    ptr::NonNull,
};

pub struct Box<T, A>
where
    T: ?Sized,
    A: Allocator,
{
    value: NonNull<T>,
    allocator: A,
}

impl<T, A> Box<T, A>
where
    A: Allocator,
{
    pub fn new(value: T, allocator: A) -> Result<Self, AllocError> {
        let block = allocator.allocate(Layout::new::<T>())?.cast::<T>();

        unsafe { block.write(value) };

        Ok(Self {
            value: block,
            allocator,
        })
    }
}

impl<T, A> Deref for Box<T, A>
where
    T: ?Sized,
    A: Allocator,
{
    type Target = T;

    fn deref(&self) -> &T {
        unsafe { self.value.as_ref() }
    }
}

impl<T, A> DerefMut for Box<T, A>
where
    T: ?Sized,
    A: Allocator,
{
    fn deref_mut(&mut self) -> &mut T {
        unsafe { self.value.as_mut() }
    }
}

impl<T, A> Drop for Box<T, A>
where
    T: ?Sized,
    A: Allocator,
{
    fn drop(&mut self) {
        let layout = Layout::for_value(&**self);

        unsafe {
            self.value.drop_in_place();

            self.allocator.deallocate(self.value.cast(), layout);
        }
    }
}
