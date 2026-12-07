use ::core::alloc::{AllocError, Allocator};

use crate::Vec;

pub struct VecDeque<T, A>
where
    A: Allocator,
{
    storage: Vec<T, A>,
    head: usize,
    len: usize,
}

impl<T, A> VecDeque<T, A>
where
    A: Allocator,
{
    pub fn new(allocator: A) -> Self {
        Self {
            storage: Vec::new(allocator),
            head: 0,
            len: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn capacity(&self) -> usize {
        self.storage.capacity()
    }

    pub fn push_back(&mut self, value: T) -> Result<(), T> {
        if self.reserve(1).is_err() {
            return Err(value);
        }

        self.push_back_within_capacity(value)
    }

    pub fn push_back_within_capacity(&mut self, value: T) -> Result<(), T> {
        if self.len == self.capacity() {
            return Err(value);
        }

        let tail = self.index(self.len);

        self.storage.spare_capacity_mut()[tail].write(value);

        self.len = self
            .len
            .checked_add(1)
            .expect("The element must fit in the reserved capacity.");

        Ok(())
    }

    pub fn pop_front(&mut self) -> Option<T> {
        let len = self.len.checked_sub(1)?;

        let head = self.head;

        self.head = self.index(1);

        self.len = len;

        Some(unsafe { self.storage.spare_capacity_mut()[head].assume_init_read() })
    }

    pub fn reserve(&mut self, additional: usize) -> Result<(), AllocError> {
        let required = self.len.checked_add(additional).ok_or(AllocError)?;

        let capacity = self.capacity();

        if required > capacity {
            self.storage.reserve(required)?;
            self.storage.spare_capacity_mut()[..capacity].rotate_left(self.head);
            self.head = 0;
        }

        Ok(())
    }

    fn index(&self, offset: usize) -> usize {
        let until_end = self
            .capacity()
            .checked_sub(self.head)
            .expect("The head must be within the deque capacity.");

        match offset.checked_sub(until_end) {
            Some(index) => index,
            None => self
                .head
                .checked_add(offset)
                .expect("The index must fit in the deque capacity."),
        }
    }
}

impl<T, A> Drop for VecDeque<T, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        while self.pop_front().is_some() {}
    }
}
