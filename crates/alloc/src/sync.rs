use ::core::{
    alloc::{AllocError, Allocator, Layout},
    mem::ManuallyDrop,
    ops::Deref,
    ptr::NonNull,
    sync::atomic::{AtomicUsize, Ordering, fence},
};

pub struct Arc<T, A>
where
    A: Allocator,
{
    ptr: NonNull<Inner<T, A>>,
}

impl<T, A> Arc<T, A>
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

    pub unsafe fn clone_from_raw(ptr: *const T) -> Self {
        let this = ManuallyDrop::new(unsafe { Self::from_raw(ptr) });

        Self::clone(&this)
    }

    pub unsafe fn from_raw(ptr: *const T) -> Self {
        let ptr = NonNull::new(ptr.cast_mut().cast())
            .expect("The pointer from Arc::into_raw must be non-null.");

        Self { ptr }
    }

    fn inner(this: &Self) -> &Inner<T, A> {
        unsafe { this.ptr.as_ref() }
    }
}

unsafe impl<T, A> Send for Arc<T, A>
where
    T: Send + Sync,
    A: Allocator + Send + Sync,
{
}

unsafe impl<T, A> Sync for Arc<T, A>
where
    T: Send + Sync,
    A: Allocator + Send + Sync,
{
}

impl<T, A> Deref for Arc<T, A>
where
    A: Allocator,
{
    type Target = T;

    fn deref(&self) -> &T {
        &Self::inner(self).value
    }
}

impl<T, A> Clone for Arc<T, A>
where
    A: Allocator,
{
    fn clone(&self) -> Self {
        Self::inner(self).strong.increment();

        Self { ptr: self.ptr }
    }
}

impl<T, A> Drop for Arc<T, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        if !Self::inner(self).strong.decrement() {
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
    pub fn upgrade(&self) -> Option<Arc<T, A>> {
        let strong = unsafe { &(*self.ptr.as_ptr()).strong };

        strong.increment_if_nonzero().then(|| Arc { ptr: self.ptr })
    }

    fn weak_count(&self) -> &Count {
        unsafe { &(*self.ptr.as_ptr()).weak }
    }
}

unsafe impl<T, A> Send for Weak<T, A>
where
    T: Send + Sync,
    A: Allocator + Send + Sync,
{
}

unsafe impl<T, A> Sync for Weak<T, A>
where
    T: Send + Sync,
    A: Allocator + Send + Sync,
{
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
        if !self.weak_count().decrement() {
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

struct Count(AtomicUsize);

impl Count {
    fn new() -> Self {
        Self(AtomicUsize::new(1))
    }

    fn increment(&self) {
        self.0
            .update(Ordering::Relaxed, Ordering::Relaxed, Self::incremented);
    }

    fn increment_if_nonzero(&self) -> bool {
        self.0
            .try_update(Ordering::Acquire, Ordering::Relaxed, |count| {
                (count > 0).then(|| Self::incremented(count))
            })
            .is_ok()
    }

    fn incremented(count: usize) -> usize {
        count
            .checked_add(1)
            .expect("The reference count must be less than usize::MAX before an increment.")
    }

    fn decrement(&self) -> bool {
        let previous = self
            .0
            .try_update(Ordering::Release, Ordering::Relaxed, |count| {
                count.checked_sub(1)
            })
            .expect("The reference count must be greater than zero before a decrement.");

        if previous != 1 {
            return false;
        }

        fence(Ordering::Acquire);

        true
    }
}
