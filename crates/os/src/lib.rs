#![no_std]
#![cfg_attr(feature = "process", feature(abort_immediate))]

#[cfg(test)]
::startup::entry!(run_tests);

#[cfg(not(all(target_arch = "aarch64", target_os = "linux")))]
compile_error!("This crate requires aarch64 and Linux.");

#[cfg(feature = "io")]
pub mod io;
#[cfg(feature = "io_uring")]
pub mod io_uring;
#[cfg(feature = "mm")]
pub mod mm;
#[cfg(feature = "process")]
pub mod process;

use ::core::fmt::{self, Display, Formatter};

const EINTR: u16 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Io(u16),
    Overflow,
    WriteZero,
}

impl Error {
    pub const fn is_interrupted(self) -> bool {
        matches!(self, Self::Io(EINTR))
    }

    /// Returns true for Linux `ENOMEM`.
    pub const fn is_out_of_memory(self) -> bool {
        matches!(self, Self::Io(12))
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(value) => Display::fmt(value, f),
            Self::Overflow => f.write_str("integer overflow"),
            Self::WriteZero => f.write_str("write returned zero bytes"),
        }
    }
}

impl ::core::error::Error for Error {}

#[cfg(any(
    feature = "io",
    feature = "io_uring",
    feature = "mm",
    feature = "process"
))]
unsafe fn syscall(number: usize, args: [usize; 6]) -> Result<isize, Error> {
    let result: isize;

    unsafe {
        ::core::arch::asm!(
            "svc #0",
            in("x8") number,
            inlateout("x0") args[0] => result,
            in("x1") args[1],
            in("x2") args[2],
            in("x3") args[3],
            in("x4") args[4],
            in("x5") args[5],
            options(nostack),
        );
    }

    if (-4095..0).contains(&result) {
        let value = result
            .unsigned_abs()
            .try_into()
            .map_err(|_| Error::Overflow)?;

        return Err(Error::Io(value));
    }

    Ok(result)
}
