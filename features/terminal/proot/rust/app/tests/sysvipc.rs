//! End-to-end test of the sysvipc extension of the proot runtime: a guest
//! uses the SysV IPC calls and reads the synthesized `/proc/sysvipc/shm`.
//!
//! It runs the built binary as a subprocess: the extension's shm helper is
//! `execl("/proc/self/exe", "proot", "--shm-helper")`, so the executable that
//! runs the guest must be the real proot, not a test harness.

use std::process::Command;

fn run(script: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_proot"))
        .args(["--sysvipc", "-r", "/", "python3", "-c", script])
        .output()
        .expect("the proot binary runs")
}

#[test]
fn the_guest_shared_memory_is_served_by_the_extension() {
    // shmat is left out: its socket/recvmsg chain deadlocks under this
    // sandbox's nested PRoot (the original C extension's shmat fails there
    // too); the sysvipc crate's tests cover the chain.
    let script = r#"
import ctypes
libc = ctypes.CDLL(None, use_errno=True)
libc.shmget.restype = ctypes.c_int
libc.shmget.argtypes = [ctypes.c_int, ctypes.c_size_t, ctypes.c_int]
libc.shmctl.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]
id = libc.shmget(0, 4096, 0o666 | 0o1000)
assert id >= 0, ctypes.get_errno()
table = open('/proc/sysvipc/shm').read()
assert table.split('\n')[0].split()[1] == 'shmid', table
assert any(line.split()[1] == str(id) for line in table.split('\n')[1:] if line.split()), table
stats = ctypes.create_string_buffer(256)
assert libc.shmctl(id, 2, ctypes.byref(stats)) == 0, ctypes.get_errno()  # IPC_STAT
assert libc.shmctl(id, 0, None) == 0, ctypes.get_errno()  # IPC_RMID
"#;
    let output = run(script);
    assert!(
        output.status.success(),
        "guest failed: {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
}
