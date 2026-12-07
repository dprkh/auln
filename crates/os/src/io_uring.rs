use super::{Error, syscall};

const SYS_IO_URING_SETUP: usize = 425;
const SYS_IO_URING_ENTER: usize = 426;
const SYS_IO_URING_REGISTER: usize = 427;

pub const IORING_SETUP_SQPOLL: u32 = 2;
pub const IORING_SETUP_CQSIZE: u32 = 8;
pub const IORING_SETUP_NO_MMAP: u32 = 0x4000;
pub const IORING_SETUP_REGISTERED_FD_ONLY: u32 = 0x8000;

pub const IORING_ENTER_GETEVENTS: u32 = 1;
pub const IORING_ENTER_REGISTERED_RING: u32 = 16;

pub const IORING_REGISTER_FILES_UPDATE: u32 = 6;
pub const IORING_REGISTER_FILES2: u32 = 13;
pub const IORING_UNREGISTER_RING_FDS: u32 = 21;
pub const IORING_REGISTER_SYNC_CANCEL: u32 = 24;
pub const IORING_REGISTER_QUERY: u32 = 35;

pub const IORING_REGISTER_USE_REGISTERED_RING: u32 = 0x8000_0000;

pub const IORING_RSRC_REGISTER_SPARSE: u32 = 1;

pub const IO_URING_QUERY_SCQ: u32 = 2;

pub const IORING_OP_NOP: u8 = 0;
pub const IORING_OP_ASYNC_CANCEL: u8 = 14;
pub const IORING_OP_OPENAT: u8 = 18;
pub const IORING_OP_CLOSE: u8 = 19;
pub const IORING_OP_WRITE: u8 = 23;

pub const IOSQE_FIXED_FILE: u8 = 1;
pub const IOSQE_IO_DRAIN: u8 = 2;

pub const IORING_ASYNC_CANCEL_ALL: u32 = 1;
pub const IORING_ASYNC_CANCEL_ANY: u32 = 4;

pub const IORING_FILE_INDEX_ALLOC: u32 = u32::MAX;

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_uring_sync_cancel_reg {
    pub addr: u64,
    pub fd: i32,
    pub flags: u32,
    pub timeout: [i64; 2],
    pub opcode: u8,
    pub pad: [u8; 7],
    pub pad2: [u64; 3],
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_uring_rsrc_update {
    pub offset: u32,
    pub resv: u32,
    pub data: u64,
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct io_uring_sqe {
    pub opcode: u8,
    pub flags: u8,
    pub ioprio: u16,
    pub fd: i32,
    pub off: u64,
    pub addr: u64,
    pub len: u32,
    pub rw_flags: u32,
    pub user_data: u64,
    pub buf_index: u16,
    pub personality: u16,
    pub file_index: u32,
    pub addr3: u64,
    pub __pad2: [u64; 1],
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_uring_cqe {
    pub user_data: u64,
    pub res: i32,
    pub flags: u32,
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_uring_params {
    pub sq_entries: u32,
    pub cq_entries: u32,
    pub flags: u32,
    pub sq_thread_cpu: u32,
    pub sq_thread_idle: u32,
    pub features: u32,
    pub wq_fd: u32,
    pub resv: [u32; 3],
    pub sq_off: io_sqring_offsets,
    pub cq_off: io_cqring_offsets,
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_sqring_offsets {
    pub head: u32,
    pub tail: u32,
    pub ring_mask: u32,
    pub ring_entries: u32,
    pub flags: u32,
    pub dropped: u32,
    pub array: u32,
    pub resv1: u32,
    pub user_addr: u64,
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_cqring_offsets {
    pub head: u32,
    pub tail: u32,
    pub ring_mask: u32,
    pub ring_entries: u32,
    pub overflow: u32,
    pub cqes: u32,
    pub flags: u32,
    pub resv1: u32,
    pub user_addr: u64,
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_uring_query_hdr {
    pub next_entry: u64,
    pub query_data: u64,
    pub query_op: u32,
    pub size: u32,
    pub result: i32,
    pub __resv: [u32; 3],
}

#[allow(non_camel_case_types)]
#[repr(C)]
#[derive(Default)]
pub struct io_uring_query_scq {
    pub hdr_size: u64,
    pub hdr_alignment: u64,
}

#[repr(C)]
#[derive(Default)]
pub struct io_uring_rsrc_register {
    pub nr: u32,
    pub flags: u32,
    pub resv: u64,
    pub data: u64,
    pub tags: u64,
}

pub unsafe fn io_uring_setup(entries: u32, params: &mut io_uring_params) -> Result<i32, Error> {
    let entry_count = entries.try_into().map_err(|_| Error::Overflow)?;

    let params_address = ::core::ptr::from_mut(params).expose_provenance();

    let args = [entry_count, params_address, 0, 0, 0, 0];

    let result = unsafe { syscall(SYS_IO_URING_SETUP, args) }?;

    result.try_into().map_err(|_| Error::Overflow)
}

pub unsafe fn io_uring_register(
    fd: i32,
    opcode: u32,
    arg: *mut ::core::ffi::c_void,
    nr_args: u32,
) -> Result<i32, Error> {
    let fd_bits = u32::from_ne_bytes(fd.to_ne_bytes())
        .try_into()
        .map_err(|_| Error::Overflow)?;

    let opcode = opcode.try_into().map_err(|_| Error::Overflow)?;

    let arg_address = arg.expose_provenance();

    let arg_count = nr_args.try_into().map_err(|_| Error::Overflow)?;

    let args = [fd_bits, opcode, arg_address, arg_count, 0, 0];

    let result = unsafe { syscall(SYS_IO_URING_REGISTER, args) }?;

    result.try_into().map_err(|_| Error::Overflow)
}

pub unsafe fn io_uring_enter(
    fd: i32,
    to_submit: u32,
    min_complete: u32,
    flags: u32,
) -> Result<usize, Error> {
    let fd = fd.try_into().map_err(|_| Error::Overflow)?;

    let to_submit = to_submit.try_into().map_err(|_| Error::Overflow)?;

    let min_complete = min_complete.try_into().map_err(|_| Error::Overflow)?;

    let flags = flags.try_into().map_err(|_| Error::Overflow)?;

    let args = [fd, to_submit, min_complete, flags, 0, 0];

    let count = unsafe { syscall(SYS_IO_URING_ENTER, args) }?;

    count.try_into().map_err(|_| Error::Overflow)
}
