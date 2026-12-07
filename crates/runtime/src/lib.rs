#![no_std]

mod error;
pub mod io;

pub use self::{error::Error, io::RegisteredFile};

use ::alloc::{Arc, Rc, Vec, VecDeque, rc, sync};

use ::core::{
    alloc::{AllocError, Allocator, Layout},
    cell::{RefCell, UnsafeCell},
    future::Future,
    mem::{self, ManuallyDrop},
    pin::Pin,
    ptr::NonNull,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    task::{self, Poll, RawWaker, RawWakerVTable, Waker},
};

const CLOSED_TASK_INDEX: usize = usize::MAX;

pub struct Runtime<'r, A>
where
    A: Allocator,
{
    inner: Rc<Inner<'r, A>, A>,
}

impl<'r, A> Runtime<'r, A>
where
    A: Allocator + Clone + Send + Sync + 'static,
{
    pub fn builder() -> RuntimeBuilder<A> {
        RuntimeBuilder {
            options: io::RingOptions::default(),
            allocator: ::core::marker::PhantomData,
        }
    }

    pub fn spawn<F, T>(&self, task: F) -> Result<JoinHandle<T, A>, Error>
    where
        F: AsyncFnOnce(Context<'r, A>) -> T + 'r,
        T: 'r,
    {
        let context = Context {
            inner: Rc::downgrade(&self.inner),
        };

        context.clone().spawn(async move { task(context).await })
    }

    pub fn block(&mut self) -> Result<(), Error> {
        loop {
            match self.inner.scheduler.poll_ready() {
                Schedule::Ready => self.inner.ring.submit()?,
                Schedule::Waiting => self.inner.ring.wait()?,
                Schedule::Finished => return Ok(()),
            }
        }
    }

    pub fn shutdown(self) {
        drop(self);
    }
}

struct Inner<'r, A>
where
    A: Allocator,
{
    scheduler: Scheduler<'r, A>,
    ring: io::RingResources,
}

#[must_use]
pub struct RuntimeBuilder<A> {
    options: io::RingOptions,
    allocator: ::core::marker::PhantomData<fn() -> A>,
}

impl<A> RuntimeBuilder<A> {
    pub const fn submission_entries(mut self, entries: u32) -> Self {
        self.options.submission_entries = entries;
        self
    }

    pub const fn completion_entries(mut self, entries: u32) -> Self {
        self.options.completion_entries = Some(entries);
        self
    }

    pub const fn registered_file_slots(mut self, slots: u32) -> Self {
        self.options.registered_file_slots = slots;
        self
    }

    pub fn build<'r>(self, allocator: A) -> Result<Runtime<'r, A>, Error>
    where
        A: Allocator + Clone + Send + Sync + 'static,
    {
        let inner = Inner {
            scheduler: Scheduler::new(allocator.clone())?,
            ring: io::RingResources::setup(&self.options)?,
        };

        Ok(Runtime {
            inner: Rc::new(inner, allocator)?,
        })
    }
}

#[derive(Clone)]
pub struct Context<'r, A>
where
    A: Allocator,
{
    inner: rc::Weak<Inner<'r, A>, A>,
}

impl<'r, A> Context<'r, A>
where
    A: Allocator + Clone + Send + Sync + 'static,
{
    pub fn spawn<F>(&self, future: F) -> Result<JoinHandle<F::Output, A>, Error>
    where
        F: Future + 'r,
        F::Output: 'r,
    {
        let ready = self.owner()?.scheduler.ready.clone();

        let allocator = Arc::allocator(&ready);

        let (handle, mut result) = JoinHandle::new(allocator.clone())?;

        let wake = Arc::new(
            TaskWake {
                ready: Arc::downgrade(&ready),
                index: AtomicUsize::new(CLOSED_TASK_INDEX),
                notified: AtomicBool::new(true),
                polling: AtomicBool::new(false),
            },
            allocator.clone(),
        )?;

        let task = Task::new(
            async move { result.publish(Ok(future.await)) },
            wake.clone(),
        )?;

        let owner = self.reserve_task(&ready, allocator)?;

        let mut tasks = owner.scheduler.tasks.borrow_mut();
        wake.index.store(tasks.len(), Ordering::Relaxed);

        let pushed = tasks.push(task);
        drop(tasks);
        pushed.map_err(|_| Error::Allocation)?;

        ready.lock().push_back(wake);
        Ok(handle)
    }

    fn owner(&self) -> Result<Rc<Inner<'r, A>, A>, Error> {
        self.inner.upgrade().ok_or(Error::RuntimeClosed)
    }

    fn reserve_task(
        &self,
        ready: &ReadyQueue<A>,
        allocator: &A,
    ) -> Result<Rc<Inner<'r, A>, A>, Error> {
        loop {
            let capacity = {
                let owner = self.owner()?;

                let tasks = owner.scheduler.tasks.borrow();

                if tasks.len() < tasks.capacity() {
                    drop(tasks);
                    return Ok(owner);
                }

                tasks.capacity().max(2).checked_mul(2).ok_or(AllocError)?
            };

            let mut replacement = Vec::new(allocator.clone());
            replacement.reserve(capacity)?;
            ready.ensure_capacity(replacement.capacity(), allocator)?;

            let owner = self.owner()?;

            let mut tasks = owner.scheduler.tasks.borrow_mut();
            if tasks.len() == tasks.capacity() && tasks.len() < replacement.capacity() {
                tasks.reverse();
                while let Some(last) = tasks.len().checked_sub(1) {
                    let pushed = replacement.push(tasks.swap_remove(last));
                    assert!(
                        pushed.is_ok(),
                        "The replacement must have space for all tasks."
                    );
                }
                mem::swap(&mut *tasks, &mut replacement);
            }
        }
    }
}

pub struct JoinHandle<T, A>
where
    A: Allocator,
{
    state: Rc<RefCell<JoinState<T>>, A>,
}

impl<T, A> JoinHandle<T, A>
where
    A: Allocator,
{
    pub fn take(&mut self) -> Option<Result<T, Error>> {
        self.state.borrow_mut().take()
    }

    fn new(allocator: A) -> Result<(Self, TaskResult<T, A>), AllocError> {
        let state = Rc::new(RefCell::new(JoinState::Pending(None)), allocator)?;

        let result = TaskResult {
            state: Some(Rc::downgrade(&state)),
        };

        Ok((Self { state }, result))
    }
}

impl<T, A> Future for JoinHandle<T, A>
where
    A: Allocator,
{
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut task::Context<'_>) -> Poll<Self::Output> {
        let waker = cx.waker().clone();

        let mut state = self.state.borrow_mut();
        if let JoinState::Pending(stored) = &mut *state {
            let previous_waker = stored.replace(waker);
            drop(state);
            drop(previous_waker);
            return Poll::Pending;
        }

        Poll::Ready(
            state
                .take()
                .expect("The future must be polled only until it returns its result."),
        )
    }
}

struct TaskResult<T, A>
where
    A: Allocator,
{
    state: Option<rc::Weak<RefCell<JoinState<T>>, A>>,
}

impl<T, A> TaskResult<T, A>
where
    A: Allocator,
{
    fn publish(&mut self, result: Result<T, Error>) {
        if let Some(state) = self.state.take().and_then(|state| state.upgrade()) {
            if let JoinState::Pending(Some(waker)) = state.replace(JoinState::Ready(result)) {
                waker.wake();
            }
        }
    }
}

impl<T, A> Drop for TaskResult<T, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        self.publish(Err(Error::TaskCancelled));
    }
}

enum JoinState<T> {
    Pending(Option<Waker>),
    Ready(Result<T, Error>),
    Taken,
}

impl<T> JoinState<T> {
    fn take(&mut self) -> Option<Result<T, Error>> {
        match mem::replace(self, Self::Taken) {
            Self::Ready(result) => Some(result),
            previous => {
                *self = previous;
                None
            }
        }
    }
}

struct Scheduler<'r, A>
where
    A: Allocator,
{
    tasks: RefCell<Vec<Task<'r, A>, A>>,
    ready: Arc<ReadyQueue<A>, A>,
}

impl<'r, A> Scheduler<'r, A>
where
    A: Allocator + Clone + Send + Sync + 'static,
{
    fn new(allocator: A) -> Result<Self, AllocError> {
        let ready = ReadyQueue {
            locked: AtomicBool::new(false),
            entries: UnsafeCell::new(VecDeque::new(allocator.clone())),
        };

        Ok(Self {
            tasks: RefCell::new(Vec::new(allocator.clone())),
            ready: Arc::new(ready, allocator)?,
        })
    }

    fn poll_ready(&self) -> Schedule {
        let ready_count = self.ready.lock().entries().len();
        for _ in 0..ready_count {
            let wake = {
                let mut ready = self.ready.lock();

                let wake = ready
                    .entries()
                    .pop_front()
                    .expect("The ready batch must contain a task.");
                wake.polling.store(true, Ordering::Relaxed);
                wake.notified.store(false, Ordering::Relaxed);
                wake
            };

            let index = wake.index.load(Ordering::Relaxed);

            let mut future = self.tasks.borrow()[index].future;

            let waker = TaskWake::waker(&wake);

            let future = unsafe { Pin::new_unchecked(future.as_mut()) };

            let poll = future.poll(&mut task::Context::from_waker(&waker));

            let mut ready = self.ready.lock();
            wake.polling.store(false, Ordering::Relaxed);
            if poll.is_pending() {
                if wake.notified.load(Ordering::Relaxed) {
                    ready.push_back(wake);
                }
                continue;
            }
            wake.index.store(CLOSED_TASK_INDEX, Ordering::Relaxed);
            drop(ready);

            let mut tasks = self.tasks.borrow_mut();

            let finished = tasks.swap_remove(index);
            if let Some(moved) = tasks.get(index) {
                moved.wake.index.store(index, Ordering::Relaxed);
            }
            drop(tasks);
            drop(finished);
        }

        if self.tasks.borrow().is_empty() {
            Schedule::Finished
        } else if self.ready.lock().entries().is_empty() {
            Schedule::Waiting
        } else {
            Schedule::Ready
        }
    }
}

impl<A> Drop for Scheduler<'_, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        let _guard = self.ready.lock();
        for task in self.tasks.get_mut().iter() {
            task.wake.index.store(CLOSED_TASK_INDEX, Ordering::Relaxed);
        }
    }
}

enum Schedule {
    Ready,
    Waiting,
    Finished,
}

struct Task<'r, A>
where
    A: Allocator,
{
    future: NonNull<dyn Future<Output = ()> + 'r>,
    wake: Arc<TaskWake<A>, A>,
}

impl<'r, A> Task<'r, A>
where
    A: Allocator,
{
    fn new<F>(future: F, wake: Arc<TaskWake<A>, A>) -> Result<Self, AllocError>
    where
        F: Future<Output = ()> + 'r,
    {
        let ptr = Arc::allocator(&wake)
            .allocate(Layout::new::<F>())?
            .cast::<F>();
        unsafe { ptr.write(future) };
        Ok(Self { future: ptr, wake })
    }
}

impl<A> Drop for Task<'_, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        let layout = Layout::for_value(unsafe { self.future.as_ref() });
        unsafe {
            self.future.drop_in_place();
            Arc::allocator(&self.wake).deallocate(self.future.cast(), layout);
        }
    }
}

struct ReadyQueue<A>
where
    A: Allocator,
{
    locked: AtomicBool,
    entries: UnsafeCell<VecDeque<Arc<TaskWake<A>, A>, A>>,
}

impl<A> ReadyQueue<A>
where
    A: Allocator,
{
    fn ensure_capacity(&self, capacity: usize, allocator: &A) -> Result<(), AllocError>
    where
        A: Clone,
    {
        if self.lock().entries().capacity() >= capacity {
            return Ok(());
        }

        let mut replacement = VecDeque::new(allocator.clone());
        replacement.reserve(capacity)?;

        let mut ready = self.lock();
        if ready.entries().capacity() >= capacity {
            return Ok(());
        }
        mem::swap(ready.entries(), &mut replacement);
        while let Some(wake) = replacement.pop_front() {
            ready.push_back(wake);
        }
        Ok(())
    }

    fn lock(&self) -> ReadyQueueGuard<'_, A> {
        while self.locked.swap(true, Ordering::Acquire) {
            while self.locked.load(Ordering::Relaxed) {
                ::core::hint::spin_loop();
            }
        }
        ReadyQueueGuard { queue: self }
    }
}

unsafe impl<A> Send for ReadyQueue<A> where A: Allocator + Send + Sync {}
unsafe impl<A> Sync for ReadyQueue<A> where A: Allocator + Send + Sync {}

struct ReadyQueueGuard<'q, A>
where
    A: Allocator,
{
    queue: &'q ReadyQueue<A>,
}

impl<A> ReadyQueueGuard<'_, A>
where
    A: Allocator,
{
    fn push_back(&mut self, wake: Arc<TaskWake<A>, A>) {
        assert!(
            self.entries().push_back_within_capacity(wake).is_ok(),
            "The ready queue must have space for each unfinished task."
        );
    }

    fn entries(&mut self) -> &mut VecDeque<Arc<TaskWake<A>, A>, A> {
        unsafe { &mut *self.queue.entries.get() }
    }
}

impl<A> Drop for ReadyQueueGuard<'_, A>
where
    A: Allocator,
{
    fn drop(&mut self) {
        self.queue.locked.store(false, Ordering::Release);
    }
}

struct TaskWake<A>
where
    A: Allocator,
{
    ready: sync::Weak<ReadyQueue<A>, A>,
    index: AtomicUsize,
    notified: AtomicBool,
    polling: AtomicBool,
}

impl<A> TaskWake<A>
where
    A: Allocator + Send + Sync + 'static,
{
    const VTABLE: RawWakerVTable = RawWakerVTable::new(
        Self::clone_raw,
        Self::wake_raw,
        Self::wake_by_ref_raw,
        Self::drop_raw,
    );

    fn waker(wake: &Arc<Self, A>) -> Waker {
        unsafe { Waker::from_raw(Self::into_raw(wake.clone())) }
    }

    fn into_raw(wake: Arc<Self, A>) -> RawWaker {
        RawWaker::new(Arc::into_raw(wake).cast(), &Self::VTABLE)
    }

    unsafe fn clone_raw(data: *const ()) -> RawWaker {
        Self::into_raw(unsafe { Arc::clone_from_raw(data.cast()) })
    }

    unsafe fn wake_raw(data: *const ()) {
        let wake = unsafe { Arc::<Self, A>::from_raw(data.cast()) };
        Self::notify(&wake);
    }

    unsafe fn wake_by_ref_raw(data: *const ()) {
        let wake = ManuallyDrop::new(unsafe { Arc::<Self, A>::from_raw(data.cast()) });
        Self::notify(&wake);
    }

    unsafe fn drop_raw(data: *const ()) {
        drop(unsafe { Arc::<Self, A>::from_raw(data.cast()) });
    }

    fn notify(wake: &Arc<Self, A>) {
        let Some(ready) = wake.ready.upgrade() else {
            return;
        };

        let mut ready = ready.lock();
        if wake.index.load(Ordering::Relaxed) != CLOSED_TASK_INDEX
            && !wake.notified.swap(true, Ordering::Relaxed)
            && !wake.polling.load(Ordering::Relaxed)
        {
            ready.push_back(wake.clone());
        }
    }
}
