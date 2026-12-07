use super::syscall;

const SYS_EXIT_GROUP: usize = 94;

pub fn exit_group(status: i32) -> ! {
    let status: i64 = status.try_into().into_ok();

    let args = [usize::from_ne_bytes(status.to_ne_bytes()), 0, 0, 0, 0, 0];

    let _ = unsafe { syscall(SYS_EXIT_GROUP, args) };

    ::core::process::crash()
}
