use ::core::{
    alloc::{AllocError, Allocator, Layout},
    cell::Cell,
    mem::ManuallyDrop,
    ops::Deref,
    ptr::NonNull,
};

pub struct Rc<T, A>
where
    A: Allocator,
{
    ptr: NonNull<Inner<T, A>>,
}

impl<T, A> Rc<T, A>
where
    A: Allocator,
{
    pub fn new(value: T, allocator: A) -> Result<Self, AllocError> {
        let ptr = allocator
            .allocate(Layout::new::<Inner<T, A>>())?
            .cast::<Inner<T, A>>();

        let inner = Inner {
            value,
            strong: Count::new(),
            weak: Count::new(),
            allocator,
        };

        unsafe { ptr.write(inner) };

        Ok(Self { ptr })
    }

    pub fn allocator(this: &Self) -> &A {
        &Self::inner(this).allocator
    }

    pub fn downgrade(this: &Self) -> Weak<T, A> {
        Self::inner(this).weak.increment();

        Weak { ptr: this.ptr }
    }

    pub fn as_ptr(this: &Self) -> *const T {
        this.ptr.as_ptr().cast()
    }

    pub fn into_raw(this: Self) -> *const T {
        Self::as_ptr(&ManuallyDrop::new(this))
    }

    pub unsafe fn from_raw(ptr: *const T) -> Self {
        let ptr = NonNull::new(ptr.cast_mut().cast())
            .expect("The pointer from Rc::into_raw must be non-null.");

        Self { ptr }
    }

    fn inner(this: &Self) -> &Inner<T, A> {
        unsafe { this.ptr.as_ref() }
    }
}

impl<T, A> Deref for Rc<T, A>
where
    A: Allocator,
{
    type Target = T;

    fn deref(&self) -> &T {
        &Self::inner(self).value
    }
}

impl<T, A> Clone for Rc<T, A>
where
    A: Allocator,
{
    fn clone(&self) -> Self {
        Self::inner(self).strong.increment();

        Self { ptr: self.ptr }
    }
}

impl<T, A> Drop for Rc<T, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        if Self::inner(self).strong.decrement() != 0 {
            return;
        }

        let implicit_weak = Weak { ptr: self.ptr };

        unsafe { self.ptr.cast::<T>().drop_in_place() };

        drop(implicit_weak);
    }
}

pub struct Weak<T, A>
where
    A: Allocator,
{
    ptr: NonNull<Inner<T, A>>,
}

impl<T, A> Weak<T, A>
where
    A: Allocator,
{
    pub fn upgrade(&self) -> Option<Rc<T, A>> {
        let strong = unsafe { &(*self.ptr.as_ptr()).strong };

        if strong.is_zero() {
            return None;
        }

        strong.increment();

        Some(Rc { ptr: self.ptr })
    }

    fn weak_count(&self) -> &Count {
        unsafe { &(*self.ptr.as_ptr()).weak }
    }
}

impl<T, A> Clone for Weak<T, A>
where
    A: Allocator,
{
    fn clone(&self) -> Self {
        self.weak_count().increment();

        Self { ptr: self.ptr }
    }
}

impl<T, A> Drop for Weak<T, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        if self.weak_count().decrement() != 0 {
            return;
        }

        unsafe {
            let allocator = (&raw const (*self.ptr.as_ptr()).allocator).read();

            allocator.deallocate(self.ptr.cast(), Layout::new::<Inner<T, A>>());
        }
    }
}

#[repr(C)]
struct Inner<T, A> {
    value: T,
    strong: Count,
    weak: Count,
    allocator: A,
}

struct Count(Cell<usize>);

impl Count {
    fn new() -> Self {
        Self(Cell::new(1))
    }

    fn is_zero(&self) -> bool {
        self.0.get() == 0
    }

    fn increment(&self) {
        self.0.update(|value| {
            value
                .checked_add(1)
                .expect("The reference count must be less than usize::MAX before an increment.")
        });
    }

    fn decrement(&self) -> usize {
        let remaining = self
            .0
            .get()
            .checked_sub(1)
            .expect("The reference count must be greater than zero before a decrement.");

        self.0.set(remaining);

        remaining
    }
}
