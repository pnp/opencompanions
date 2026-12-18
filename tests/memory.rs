#[path = r"..\src\ffi\memory.rs"]
mod memory;

fn exit(status: u32) -> ! {
    panic!("process-heap operation failed with status {status}")
}
