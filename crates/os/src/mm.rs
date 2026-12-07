use ::core::ptr;

use super::{Error, syscall};

const SYS_MINCORE: usize = 232;
const SYS_MMAP: usize = 222;
const SYS_MREMAP: usize = 216;
const SYS_MUNMAP: usize = 215;

const PROT_READ_WRITE: usize = 3;

const MAP_PRIVATE_ANONYMOUS: usize = 0x22;

const MREMAP_MAYMOVE: usize = 1;

pub unsafe fn mincore(address: *const u8, length: usize, residency: *mut u8) -> Result<(), Error> {
    let args = [
        address.expose_provenance(),
        length,
        residency.expose_provenance(),
        0,
        0,
        0,
    ];

    // SAFETY: The caller supplies writable storage for each residency byte.
    unsafe { syscall(SYS_MINCORE, args) }?;

    Ok(())
}

pub fn mmap(length: usize) -> Result<*mut u8, Error> {
    let args = [
        0,
        length,
        PROT_READ_WRITE,
        MAP_PRIVATE_ANONYMOUS,
        usize::MAX,
        0,
    ];

    let result = unsafe { syscall(SYS_MMAP, args) }?;

    let address = result.try_into().map_err(|_| Error::Overflow)?;

    Ok(ptr::with_exposed_provenance_mut(address))
}

pub unsafe fn mremap(
    address: *mut u8,
    old_length: usize,
    new_length: usize,
    may_move: bool,
) -> Result<*mut u8, Error> {
    let args = [
        address.expose_provenance(),
        old_length,
        new_length,
        if may_move { MREMAP_MAYMOVE } else { 0 },
        0,
        0,
    ];

    let result = unsafe { syscall(SYS_MREMAP, args) }?;

    Ok(ptr::with_exposed_provenance_mut(usize::from_ne_bytes(
        result.to_ne_bytes(),
    )))
}

pub unsafe fn munmap(address: *mut u8, length: usize) -> Result<(), Error> {
    let args = [address.expose_provenance(), length, 0, 0, 0, 0];

    unsafe { syscall(SYS_MUNMAP, args) }?;

    Ok(())
}
