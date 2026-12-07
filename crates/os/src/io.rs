use super::{Error, syscall};

pub const STDERR_FILENO: i32 = 2;

const SYS_WRITE: usize = 64;

pub fn write_all(fd: i32, mut buf: &[u8]) -> Result<(), Error> {
    while !buf.is_empty() {
        match write(fd, buf) {
            Ok(0) => return Err(Error::WriteZero),
            Ok(written) => buf = &buf[written..],
            Err(error) if error.is_interrupted() => continue,
            Err(error) => return Err(error),
        }
    }

    Ok(())
}

pub fn write(fd: i32, buf: &[u8]) -> Result<usize, Error> {
    let fd = u32::from_ne_bytes(fd.to_ne_bytes())
        .try_into()
        .map_err(|_| Error::Overflow)?;

    let count = buf.len();

    let buf = buf.as_ptr().expose_provenance();

    let args = [fd, buf, count, 0, 0, 0];

    let result = unsafe { syscall(SYS_WRITE, args) }?;

    result.try_into().map_err(|_| Error::Overflow)
}
