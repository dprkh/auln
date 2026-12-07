use ::alloc::{Rc, rc::Weak};

use ::core::{
    alloc::{AllocError, Allocator, Layout, LayoutError},
    cell::RefCell,
    ffi::CStr,
    fmt::{self, Display, Formatter},
    future::Future,
    mem,
    num::{NonZeroU32, TryFromIntError},
    pin::Pin,
    ptr,
    sync::atomic::{AtomicU32, Ordering},
    task::{self, Poll, Waker},
};

use ::os::{
    io_uring::{
        IO_URING_QUERY_SCQ, IORING_ASYNC_CANCEL_ALL, IORING_ASYNC_CANCEL_ANY,
        IORING_ENTER_GETEVENTS, IORING_ENTER_REGISTERED_RING, IORING_FILE_INDEX_ALLOC,
        IORING_OP_ASYNC_CANCEL, IORING_OP_CLOSE, IORING_OP_NOP, IORING_OP_OPENAT, IORING_OP_WRITE,
        IORING_REGISTER_FILES_UPDATE, IORING_REGISTER_FILES2, IORING_REGISTER_QUERY,
        IORING_REGISTER_USE_REGISTERED_RING, IORING_RSRC_REGISTER_SPARSE, IORING_SETUP_CQSIZE,
        IORING_SETUP_NO_MMAP, IORING_SETUP_REGISTERED_FD_ONLY, IORING_UNREGISTER_RING_FDS,
        IOSQE_FIXED_FILE, IOSQE_IO_DRAIN, io_uring_cqe, io_uring_enter, io_uring_params,
        io_uring_query_hdr, io_uring_query_scq, io_uring_register, io_uring_rsrc_register,
        io_uring_rsrc_update, io_uring_setup, io_uring_sqe,
    },
    mm::{mmap, munmap},
};

use ::startup::page_size;

use crate::{Context, Inner};

const AT_FDCWD: i32 = -100;

const COMPLETION_ID_CANCEL_ALL: u64 = 0;
const COMPLETION_ID_DRAIN_MARKER: u64 = 1;
const COMPLETION_ID_CLOSE_FILE: u64 = 2;

pub(super) struct RingResources {
    index: i32,
    submission_queue: SubmissionQueue,
    completion_queue: CompletionQueue,
    _mapping: Mapping,
}

impl Drop for RingResources {
    fn drop(&mut self) {
        loop {
            let entry = match unsafe { self.submission_queue.pop_back() } {
                Ok(Some(entry)) => entry,
                Ok(None) => break,
                Err(_) => continue,
            };

            if entry.user_data == COMPLETION_ID_CLOSE_FILE {
                continue;
            }

            if let Ok(address) = entry.user_data.try_into() {
                unsafe { handle_discard(address) };
            }
        }

        let cancel_all = io_uring_sqe {
            opcode: IORING_OP_ASYNC_CANCEL,
            fd: -1,
            rw_flags: IORING_ASYNC_CANCEL_ANY | IORING_ASYNC_CANCEL_ALL,
            user_data: COMPLETION_ID_CANCEL_ALL,
            ..Default::default()
        };

        let drain_marker = io_uring_sqe {
            opcode: IORING_OP_NOP,
            flags: IOSQE_IO_DRAIN,
            fd: -1,
            user_data: COMPLETION_ID_DRAIN_MARKER,
            ..Default::default()
        };

        let shutdown_entries = [cancel_all, drain_marker];

        let mut entries = shutdown_entries.as_slice();

        loop {
            while let Some((entry, rest)) = entries.split_first() {
                if unsafe { self.submission_queue.push_back(*entry) }.is_err() {
                    break;
                }

                entries = rest;
            }

            let to_submit = self.submission_queue.len();

            if to_submit > 0 {
                let _ = self.enter(to_submit, 0, 0);
            }

            if let Ok(Some(entry)) = self.completion_queue.pop_front() {
                match entry.user_data {
                    COMPLETION_ID_CANCEL_ALL => {}
                    COMPLETION_ID_DRAIN_MARKER if entry.res == 0 => break,
                    COMPLETION_ID_DRAIN_MARKER => entries = ::core::slice::from_ref(&drain_marker),
                    _ => {
                        let _ = unsafe { self.handle_completion(entry) };
                    }
                }
            } else if to_submit == 0 && entries.is_empty() {
                let _ = self.enter(0, 1, IORING_ENTER_GETEVENTS);
            }
        }

        let _ = Self::unregister(self.index);
    }
}

impl RingResources {
    pub(super) fn setup(options: &RingOptions) -> Result<Self, Error> {
        let round_capacity = |entries: u32| -> Result<usize, Error> {
            usize::checked_next_power_of_two(entries.try_into()?).ok_or(Error::Overflow)
        };

        let submission_capacity = round_capacity(options.submission_entries)?;

        let completion_capacity = match options.completion_entries {
            Some(entries) => round_capacity(entries)?,
            None => submission_capacity.checked_mul(2).ok_or(Error::Overflow)?,
        };

        let page_size = page_size().ok_or(Error::InvalidLayout)?.get();

        let submission_layout = Layout::array::<io_uring_sqe>(submission_capacity)?
            .align_to(page_size)?
            .pad_to_align();

        let index_layout = Layout::array::<u32>(submission_capacity)?;

        let completion_layout = Layout::array::<io_uring_cqe>(completion_capacity)?;

        let mut header = io_uring_query_scq::default();

        let query_data = ptr::from_mut(&mut header).expose_provenance().try_into()?;

        let size = size_of::<io_uring_query_scq>().try_into()?;

        let mut query = io_uring_query_hdr {
            query_data,
            size,
            query_op: IO_URING_QUERY_SCQ,
            ..Default::default()
        };

        let arg = ptr::from_mut(&mut query).cast();

        unsafe { io_uring_register(-1, IORING_REGISTER_QUERY, arg, 0) }?;

        Error::check(query.result)?;
        if query.size < size {
            return Err(Error::InvalidLayout);
        }

        let header_size: usize = header.hdr_size.try_into()?;

        let header_and_completions = header_size
            .checked_add(completion_layout.size())
            .ok_or(Error::Overflow)?;

        let queue_layout =
            Layout::from_size_align(header_and_completions, header.hdr_alignment.try_into()?)?
                .pad_to_align()
                .extend(index_layout)?
                .0
                .align_to(page_size)?
                .pad_to_align();

        let (layout, queue_offset) = submission_layout.extend(queue_layout)?;

        let mapping_length = layout.size();

        let mapping = Mapping {
            start: mmap(mapping_length)?,
            length: mapping_length,
        };

        if mapping.start.is_null() {
            return Err(Error::InvalidLayout);
        }

        let mut params = io_uring_params {
            flags: IORING_SETUP_REGISTERED_FD_ONLY | IORING_SETUP_NO_MMAP,
            ..Default::default()
        };

        if let Some(entries) = options.completion_entries {
            params.flags |= IORING_SETUP_CQSIZE;
            params.cq_entries = entries;
        }

        let queue_base = mapping.start.wrapping_add(queue_offset);

        params.sq_off.user_addr = mapping.start.expose_provenance().try_into()?;
        params.cq_off.user_addr = queue_base.expose_provenance().try_into()?;

        let index = unsafe { io_uring_setup(options.submission_entries, &mut params) }?;

        let unregister = |_: &Error| {
            let _ = Self::unregister(index);
        };

        let mut registration = io_uring_rsrc_register {
            nr: options.registered_file_slots,
            flags: IORING_RSRC_REGISTER_SPARSE,
            ..Default::default()
        };

        let opcode = IORING_REGISTER_FILES2 | IORING_REGISTER_USE_REGISTERED_RING;

        let arg = ptr::from_mut(&mut registration).cast();

        let size = size_of::<io_uring_rsrc_register>()
            .try_into()
            .map_err(Error::from)
            .inspect_err(unregister)?;

        unsafe { io_uring_register(index, opcode, arg, size) }
            .map_err(Error::from)
            .inspect_err(unregister)?;

        let submission_queue =
            unsafe { SubmissionQueue::new(mapping.start.cast(), queue_base, &params) }
                .inspect_err(unregister)?;

        let completion_queue =
            unsafe { CompletionQueue::new(queue_base, &params) }.inspect_err(unregister)?;

        Ok(Self {
            index,
            submission_queue,
            completion_queue,
            _mapping: mapping,
        })
    }

    pub(super) fn submit(&self) -> Result<(), Error> {
        self.drive(false)
    }

    pub(super) fn wait(&self) -> Result<(), Error> {
        self.drive(true)
    }

    fn drive(&self, wait: bool) -> Result<(), Error> {
        let mut min_complete = u32::from(wait);

        let mut entered = false;

        loop {
            while let Some(entry) = self.completion_queue.pop_front()? {
                unsafe { self.handle_completion(entry) }?;
                min_complete = 0;
            }

            if entered && min_complete == 0 {
                return Ok(());
            }

            let to_submit = self.submission_queue.len();

            match self.enter(to_submit, min_complete, IORING_ENTER_GETEVENTS) {
                Ok(()) => entered = true,
                Err(error) if error.is_interrupted() => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }

    unsafe fn handle_completion(&self, entry: io_uring_cqe) -> Result<(), Error> {
        if entry.user_data == COMPLETION_ID_CLOSE_FILE {
            return Ok(());
        }

        let address = entry.user_data.try_into()?;

        unsafe { handle_completion(address, entry.res) };

        Ok(())
    }

    fn enter(&self, to_submit: u32, min_complete: u32, flags: u32) -> Result<(), ::os::Error> {
        let flags = IORING_ENTER_REGISTERED_RING | flags;

        unsafe { io_uring_enter(self.index, to_submit, min_complete, flags) }.map(|_| ())
    }

    fn release_file_slot(&self, index: u32) -> Result<(), Error> {
        let fd = -1_i32;

        let mut update = io_uring_rsrc_update {
            offset: index,
            data: ptr::from_ref(&fd).expose_provenance().try_into()?,
            ..Default::default()
        };

        let opcode = IORING_REGISTER_FILES_UPDATE | IORING_REGISTER_USE_REGISTERED_RING;

        let arg = ptr::from_mut(&mut update).cast();

        loop {
            match unsafe { io_uring_register(self.index, opcode, arg, 1) } {
                Err(error) if error.is_interrupted() => continue,
                result => return result.map(|_| ()).map_err(Error::from),
            }
        }
    }

    fn unregister(index: i32) -> Result<(), Error> {
        let mut update = io_uring_rsrc_update {
            offset: index.try_into()?,
            ..Default::default()
        };

        let opcode = IORING_UNREGISTER_RING_FDS | IORING_REGISTER_USE_REGISTERED_RING;

        let arg = ptr::from_mut(&mut update).cast();

        loop {
            match unsafe { io_uring_register(index, opcode, arg, 1) } {
                Err(error) if error.is_interrupted() => continue,
                result => return result.map(|_| ()).map_err(Error::from),
            }
        }
    }
}

impl<'r, A> Context<'r, A>
where
    A: Allocator + Clone + 'static,
{
    pub fn open_at<P>(
        &self,
        path: P,
        flags: u32,
        mode: u32,
    ) -> Result<impl Future<Output = Result<RegisteredFile<'r, A, A>, Error>> + use<'r, A, P>, Error>
    where
        P: AsRef<CStr> + 'static,
    {
        let owner = self.inner.upgrade().ok_or(Error::RuntimeClosed)?;

        self.open_at_in(path, flags, mode, Rc::allocator(&owner).clone())
    }

    pub fn open_at_in<P, R>(
        &self,
        path: P,
        flags: u32,
        mode: u32,
        allocator: R,
    ) -> Result<
        impl Future<Output = Result<RegisteredFile<'r, A, R>, Error>> + use<'r, A, P, R>,
        Error,
    >
    where
        P: AsRef<CStr> + 'static,
        R: Allocator + Clone + 'static,
    {
        let operation = OpenAt {
            path,
            flags,
            mode,
            owner: self.inner.clone(),
        };

        let request = Request::new(&self.inner, operation, allocator.clone())?;

        Ok(async move {
            let slot = request.await?;

            let slot = Rc::new(slot, allocator)?;

            slot.owner.upgrade().ok_or(Error::RuntimeClosed)?;
            Ok(RegisteredFile { slot })
        })
    }

    pub fn write<B, S>(
        &self,
        file: &RegisteredFile<'r, A, S>,
        bytes: B,
        offset: u64,
    ) -> Result<impl Future<Output = Result<usize, Error>> + use<'r, A, B, S>, Error>
    where
        B: AsRef<[u8]> + 'static,
        S: Allocator + Clone + 'static,
    {
        self.write_in(file, bytes, offset, Rc::allocator(&file.slot).clone())
    }

    pub fn write_in<B, S, R>(
        &self,
        file: &RegisteredFile<'r, A, S>,
        bytes: B,
        offset: u64,
        allocator: R,
    ) -> Result<impl Future<Output = Result<usize, Error>> + use<'r, A, B, S, R>, Error>
    where
        B: AsRef<[u8]> + 'static,
        S: Allocator + 'static,
        R: Allocator + 'static,
    {
        {
            let owner = self.inner.upgrade().ok_or(Error::RuntimeClosed)?;

            let file_owner = file.slot.owner.upgrade().ok_or(Error::RuntimeClosed)?;

            if Rc::as_ptr(&owner) != Rc::as_ptr(&file_owner) {
                return Err(Error::WrongRuntime);
            }
        }

        file.write_in(bytes, offset, allocator)
    }
}

#[derive(Clone)]
pub struct RegisteredFile<'r, A, S>
where
    A: Allocator,
    S: Allocator,
{
    slot: Rc<FileSlot<'r, A>, S>,
}

impl<'r, A, S> RegisteredFile<'r, A, S>
where
    A: Allocator + 'r,
    S: Allocator + 'static,
{
    pub fn write<B>(
        &self,
        bytes: B,
        offset: u64,
    ) -> Result<impl Future<Output = Result<usize, Error>> + use<'r, A, S, B>, Error>
    where
        B: AsRef<[u8]> + 'static,
        S: Clone,
    {
        self.write_in(bytes, offset, Rc::allocator(&self.slot).clone())
    }

    pub fn write_in<B, R>(
        &self,
        bytes: B,
        offset: u64,
        allocator: R,
    ) -> Result<impl Future<Output = Result<usize, Error>> + use<'r, A, S, B, R>, Error>
    where
        B: AsRef<[u8]> + 'static,
        R: Allocator + 'static,
    {
        let operation = Write {
            bytes,
            slot: self.slot.clone(),
            offset,
        };

        Request::new(&self.slot.owner, operation, allocator)
    }
}

struct FileSlot<'r, A>
where
    A: Allocator,
{
    index: u32,
    owner: Weak<Inner<'r, A>, A>,
}

impl<A> Drop for FileSlot<'_, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        let Some(owner) = self.owner.upgrade() else {
            return;
        };

        let file_index = self
            .index
            .checked_add(1)
            .expect("The registered file index plus one must fit in u32.");

        let close = io_uring_sqe {
            opcode: IORING_OP_CLOSE,
            file_index,
            user_data: COMPLETION_ID_CLOSE_FILE,
            ..Default::default()
        };

        if unsafe { owner.ring.submission_queue.push_back(close) }.is_err() {
            let _ = owner.ring.release_file_slot(self.index);
        }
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

#[derive(Clone, Copy, Debug)]
pub(super) struct RingOptions {
    pub(super) submission_entries: u32,
    pub(super) completion_entries: Option<u32>,
    pub(super) registered_file_slots: u32,
}

impl Default for RingOptions {
    fn default() -> Self {
        Self {
            submission_entries: 32,
            completion_entries: None,
            registered_file_slots: 32,
        }
    }
}

struct Request<O, A>
where
    O: Operation,
    A: Allocator,
{
    inner: Rc<RequestInner<O>, A>,
}

impl<O, R> Request<O, R>
where
    O: Operation,
    R: Allocator + 'static,
{
    fn new<'r, A>(owner: &Weak<Inner<'r, A>, A>, operation: O, allocator: R) -> Result<Self, Error>
    where
        A: Allocator,
        O: 'r,
    {
        owner.upgrade().ok_or(Error::RuntimeClosed)?;

        let inner = RequestInner {
            release_queued_ref: release_from_raw::<O, R>,
            operation,
            state: RefCell::new(State::Pending(None)),
        };

        let inner = Rc::new(inner, allocator)?;

        let mut entry = inner.operation.submission_entry()?;

        let queued = inner.clone();

        entry.user_data = Rc::as_ptr(&queued).expose_provenance().try_into()?;

        let owner = owner.upgrade().ok_or(Error::RuntimeClosed)?;

        unsafe { owner.ring.submission_queue.push_back(entry) }?;
        let _ = Rc::into_raw(queued);
        Ok(Self { inner })
    }
}

impl<O, A> Future for Request<O, A>
where
    O: Operation,
    A: Allocator,
{
    type Output = Result<O::Output, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<Self::Output> {
        let waker = cx.waker().clone();

        let mut state = self.inner.state.borrow_mut();

        if let State::Pending(stored_waker) = &mut *state {
            let previous_waker = stored_waker.replace(waker);

            drop(state);
            drop(previous_waker);
            return Poll::Pending;
        }

        match mem::replace(&mut *state, State::Closed) {
            State::Ready(result) => Poll::Ready(result),
            _ => panic!("The request must be polled only until it returns its result."),
        }
    }
}

impl<O, A> Drop for Request<O, A>
where
    O: Operation,
    A: Allocator,
{
    fn drop(&mut self) {
        self.inner.state.replace(State::Closed);
    }
}

unsafe fn handle_completion(address: usize, result: i32) {
    unsafe { release_queued_ref(address, Some(result)) };
}

unsafe fn handle_discard(address: usize) {
    unsafe { release_queued_ref(address, None) };
}

unsafe fn release_queued_ref(address: usize, result: Option<i32>) {
    let inner = ptr::with_exposed_provenance::<()>(address);

    let release_queued_ref = unsafe { inner.cast::<unsafe fn(*const (), Option<i32>)>().read() };

    unsafe { release_queued_ref(inner, result) };
}

unsafe fn release_from_raw<O, A>(address: *const (), result: Option<i32>)
where
    O: Operation,
    A: Allocator,
{
    let inner = unsafe { Rc::<RequestInner<O>, A>::from_raw(address.cast()) };

    let result = result
        .ok_or(Error::RuntimeClosed)
        .and_then(Error::check)
        .and_then(|value| inner.operation.map_result(value));

    let mut state = inner.state.borrow_mut();

    let State::Pending(stored_waker) = &mut *state else {
        return;
    };

    let waker = stored_waker.take();

    *state = State::Ready(result);
    drop(state);

    if let Some(waker) = waker {
        waker.wake();
    }
}

#[repr(C)]
struct RequestInner<O>
where
    O: Operation,
{
    release_queued_ref: unsafe fn(*const (), Option<i32>),
    operation: O,
    state: RefCell<State<O::Output>>,
}

enum State<O> {
    Pending(Option<Waker>),
    Ready(Result<O, Error>),
    Closed,
}

unsafe trait Operation {
    type Output;

    fn submission_entry(&self) -> Result<io_uring_sqe, Error>;

    fn map_result(&self, result: u32) -> Result<Self::Output, Error>;
}

struct OpenAt<'r, A, P>
where
    A: Allocator,
{
    owner: Weak<Inner<'r, A>, A>,
    path: P,
    flags: u32,
    mode: u32,
}

unsafe impl<'r, A, P> Operation for OpenAt<'r, A, P>
where
    A: Allocator + Clone,
    P: AsRef<CStr>,
{
    type Output = FileSlot<'r, A>;

    fn submission_entry(&self) -> Result<io_uring_sqe, Error> {
        let path = self.path.as_ref();

        let addr = path.as_ptr().expose_provenance().try_into()?;

        Ok(io_uring_sqe {
            opcode: IORING_OP_OPENAT,
            fd: AT_FDCWD,
            addr,
            rw_flags: self.flags,
            len: self.mode,
            file_index: IORING_FILE_INDEX_ALLOC,
            ..Default::default()
        })
    }

    fn map_result(&self, index: u32) -> Result<Self::Output, Error> {
        Ok(FileSlot {
            owner: self.owner.clone(),
            index,
        })
    }
}

struct Write<'r, A, B, S>
where
    A: Allocator,
    S: Allocator,
{
    bytes: B,
    slot: Rc<FileSlot<'r, A>, S>,
    offset: u64,
}

unsafe impl<A, B, S> Operation for Write<'_, A, B, S>
where
    A: Allocator,
    B: AsRef<[u8]>,
    S: Allocator,
{
    type Output = usize;

    fn submission_entry(&self) -> Result<io_uring_sqe, Error> {
        let bytes = self.bytes.as_ref();

        let fd = self.slot.index.try_into()?;

        let addr = bytes.as_ptr().expose_provenance().try_into()?;

        let len = bytes.len().try_into()?;

        Ok(io_uring_sqe {
            opcode: IORING_OP_WRITE,
            flags: IOSQE_FIXED_FILE,
            fd,
            off: self.offset,
            addr,
            len,
            ..Default::default()
        })
    }

    fn map_result(&self, bytes_written: u32) -> Result<usize, Error> {
        Ok(bytes_written.try_into()?)
    }
}

struct SubmissionQueue {
    head: *const AtomicU32,
    tail: *const AtomicU32,
    entries: *mut io_uring_sqe,
    indices: *mut u32,
    capacity: NonZeroU32,
}

impl SubmissionQueue {
    unsafe fn new(
        entries: *mut io_uring_sqe,
        queue_base: *mut u8,
        params: &io_uring_params,
    ) -> Result<Self, Error> {
        Ok(Self {
            head: ptr_at(queue_base, params.sq_off.head)?,
            tail: ptr_at(queue_base, params.sq_off.tail)?,
            entries,
            indices: ptr_at(queue_base, params.sq_off.array)?,
            capacity: NonZeroU32::new(params.sq_entries).ok_or(Error::InvalidLayout)?,
        })
    }

    unsafe fn push_back(&self, entry: io_uring_sqe) -> Result<(), Error> {
        if self.len() >= self.capacity.get() {
            return Err(Error::SubmissionQueueFull);
        }

        let tail = self.load_tail();

        let slot = tail % self.capacity;

        let index = slot.try_into()?;

        unsafe {
            self.entries.add(index).write(entry);
            self.indices.add(index).write(slot);
        }

        self.write_tail(next_position(tail));

        Ok(())
    }

    unsafe fn pop_back(&mut self) -> Result<Option<io_uring_sqe>, Error> {
        let head = self.load_head();

        let tail = self.load_tail();

        if tail == head {
            return Ok(None);
        }

        let tail = tail.checked_sub(1).unwrap_or(u32::MAX);

        let index = (tail % self.capacity).try_into()?;

        let entry = unsafe { self.entries.add(index).read() };

        self.write_tail(tail);

        Ok(Some(entry))
    }

    fn len(&self) -> u32 {
        let head = self.load_head();

        let tail = self.load_tail();

        tail.checked_sub(head)
            .or_else(|| {
                u32::MAX
                    .checked_sub(head)?
                    .checked_add(1)?
                    .checked_add(tail)
            })
            .expect("The submission queue length must fit in u32.")
    }

    fn load_head(&self) -> u32 {
        unsafe { &*self.head }.load(Ordering::Acquire)
    }

    fn load_tail(&self) -> u32 {
        unsafe { &*self.tail }.load(Ordering::Relaxed)
    }

    fn write_tail(&self, tail: u32) {
        unsafe { &*self.tail }.store(tail, Ordering::Release);
    }
}

struct CompletionQueue {
    head: *const AtomicU32,
    tail: *const AtomicU32,
    entries: *const io_uring_cqe,
    capacity: NonZeroU32,
}

impl CompletionQueue {
    unsafe fn new(queue_base: *mut u8, params: &io_uring_params) -> Result<Self, Error> {
        Ok(Self {
            head: ptr_at(queue_base, params.cq_off.head)?,
            tail: ptr_at(queue_base, params.cq_off.tail)?,
            entries: ptr_at(queue_base, params.cq_off.cqes)?,
            capacity: NonZeroU32::new(params.cq_entries).ok_or(Error::InvalidLayout)?,
        })
    }

    fn pop_front(&self) -> Result<Option<io_uring_cqe>, Error> {
        let (head, tail) = unsafe { (&*self.head, &*self.tail) };

        let position = head.load(Ordering::Relaxed);

        if position == tail.load(Ordering::Acquire) {
            return Ok(None);
        }

        let index = (position % self.capacity).try_into()?;

        let entry = unsafe { self.entries.add(index).read() };

        head.store(next_position(position), Ordering::Release);

        Ok(Some(entry))
    }
}

fn ptr_at<T>(base: *mut u8, offset: u32) -> Result<*mut T, Error> {
    Ok(base.wrapping_add(offset.try_into()?).cast())
}

fn next_position(position: u32) -> u32 {
    position.checked_add(1).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Allocation,
    InvalidLayout,
    Os(::os::Error),
    Overflow,
    SubmissionQueueFull,
    RuntimeClosed,
    WrongRuntime,
}

impl Error {
    fn check(result: i32) -> Result<u32, Self> {
        if result < 0 {
            let errno = result.unsigned_abs().try_into()?;

            return Err(Self::Os(::os::Error::Io(errno)));
        }

        Ok(result.try_into()?)
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Allocation => f.write_str("allocation failed"),
            Self::InvalidLayout => f.write_str("invalid ring memory layout"),
            Self::Os(error) => Display::fmt(error, f),
            Self::Overflow => f.write_str("integer overflow"),
            Self::RuntimeClosed => f.write_str("runtime closed"),
            Self::WrongRuntime => f.write_str("file belongs to another runtime"),
            Self::SubmissionQueueFull => f.write_str("submission queue full"),
        }
    }
}

impl ::core::error::Error for Error {
    fn source(&self) -> Option<&(dyn ::core::error::Error + 'static)> {
        match self {
            Self::Os(error) => Some(error),
            _ => None,
        }
    }
}

impl From<::os::Error> for Error {
    fn from(error: ::os::Error) -> Self {
        match error {
            ::os::Error::Overflow => Self::Overflow,
            _ => Self::Os(error),
        }
    }
}

impl From<AllocError> for Error {
    fn from(_: AllocError) -> Self {
        Self::Allocation
    }
}

impl From<LayoutError> for Error {
    fn from(_: LayoutError) -> Self {
        Self::InvalidLayout
    }
}

impl From<TryFromIntError> for Error {
    fn from(_: TryFromIntError) -> Self {
        Self::Overflow
    }
}
