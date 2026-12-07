#![no_std]

#[cfg(test)]
crate::entry!(run_tests);

use ::core::{
    fmt::{self, Write},
    num::NonZeroUsize,
    sync::atomic::{AtomicUsize, Ordering},
};

use ::os::{
    io::{STDERR_FILENO, write_all},
    process::exit_group,
};

const AT_NULL: usize = 0;
const AT_PAGESZ: usize = 6;

static PAGE_SIZE: AtomicUsize = AtomicUsize::new(0);

pub fn page_size() -> Option<NonZeroUsize> {
    NonZeroUsize::new(PAGE_SIZE.load(Ordering::Relaxed))
}

pub trait Termination {
    fn report(self) -> i32;
}

impl Termination for () {
    fn report(self) -> i32 {
        0
    }
}

impl Termination for i32 {
    fn report(self) -> i32 {
        self
    }
}

impl<T, E> Termination for Result<T, E>
where
    T: Termination,
    E: fmt::Debug,
{
    fn report(self) -> i32 {
        match self {
            Ok(value) => value.report(),
            Err(error) => {
                let _ = writeln!(Stderr, "Error: {error:?}");

                1
            }
        }
    }
}

struct Stderr;

impl Write for Stderr {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        write_all(STDERR_FILENO, text.as_bytes()).map_err(|_| fmt::Error)
    }
}

#[macro_export]
macro_rules! entry {
    ($run:path) => {
        const _: () = {
            #[unsafe(export_name = "__start_application_main")]
            extern "C" fn application_main() -> i32 {
                let run: fn() -> _ = $run;

                $crate::Termination::report(run())
            }
        };
    };
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
unsafe extern "C" fn _start() -> ! {
    ::core::arch::naked_asm!("mov x0, sp", "b {start}", start = sym start);
}

unsafe extern "C" fn start(stack: *const usize) -> ! {
    let page_size = unsafe {
        let argc = stack.read();

        let argv = stack.add(1);

        let mut envp = argv.add(argc).add(1);

        while envp.read() != 0 {
            envp = envp.add(1);
        }

        let mut entry = envp.add(1).cast::<[usize; 2]>();

        loop {
            let [key, value] = entry.read();

            match key {
                AT_PAGESZ => break value,
                AT_NULL => break 0,
                _ => entry = entry.add(1),
            }
        }
    };

    PAGE_SIZE.store(page_size, Ordering::Relaxed);

    let exit_status = unsafe { application_main() };

    exit_group(exit_status)
}

unsafe extern "C" {
    #[link_name = "__start_application_main"]
    fn application_main() -> i32;
}

// TODO: support unwinding
#[panic_handler]
fn panic(info: &::core::panic::PanicInfo<'_>) -> ! {
    let _ = writeln!(Stderr, "{info}");

    exit_group(101)
}
